#!/usr/bin/env python3
"""Saved passwords with a real Secret Service (GNOME Keyring), on Linux.

    dbus-run-session -- python3 -B scripts/test-keychain-linux.py NEW [OLD]

NEW and OLD are `kget` programs. A password that one of them saves must be
found, used, replaced and deleted by the other: an update of KGet, or of the
library that talks to the keychain, must not lose passwords. The password is
used for real, against a WebDAV server on this machine that asks for it.

Run it only in its own D-Bus session, as above: it makes a new keychain in a
temporary home folder. Needs gnome-keyring.
"""

import base64
import http.server
import os
import subprocess
import sys
import tempfile
import threading
import time

BODY = b"kget keychain test\n" * 1000
passwords = {}  # user -> password the server takes
failures = 0


class Server(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def answer(self):
        user = self.path.strip("/").split(".")[0]
        expected = base64.b64encode(f"{user}:{passwords.get(user)}".encode()).decode()
        known = self.headers.get("Authorization") == f"Basic {expected}"
        body = BODY if known else b""
        self.send_response(200 if known else 401)
        if not known:
            self.send_header("WWW-Authenticate", 'Basic realm="kget"')
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        if self.command == "GET":
            self.wfile.write(body)

    do_GET = do_HEAD = answer

    def log_message(self, *args):
        pass


def check(ok, what, detail=""):
    global failures
    failures += not ok
    print(f"{'ok  ' if ok else 'FAIL'} {what}" + (f"\n     {detail}" if not ok and detail else ""), flush=True)


def wait_for_keyring(env, limit=30):
    """Wait until the gnome-keyring opened here answers for the Secret Service.

    `gnome-keyring-daemon --daemonize` returns before it unlocks the keychain
    and takes its name on D-Bus. A kget that comes first makes D-Bus open
    another gnome-keyring, which has no unlocked keychain, and no password is
    saved. NameHasOwner only asks; it opens nothing.
    """
    ask = ["dbus-send", "--session", "--print-reply", "--dest=org.freedesktop.DBus", "/org/freedesktop/DBus",
           "org.freedesktop.DBus.NameHasOwner", "string:org.freedesktop.secrets"]
    end = time.monotonic() + limit
    while True:
        done = subprocess.run(ask, env=env, text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=limit)
        if done.returncode == 0 and "boolean true" in done.stdout:
            return
        if time.monotonic() > end:
            sys.exit(f"gnome-keyring did not take org.freedesktop.secrets on D-Bus in {limit} s; "
                     f"last answer (exit {done.returncode}): {done.stdout.strip()}")
        time.sleep(0.1)


def main():
    if len(sys.argv) not in (2, 3) or not os.environ.get("DBUS_SESSION_BUS_ADDRESS"):
        sys.exit(__doc__)
    programs = [os.path.abspath(p) for p in sys.argv[1:]]
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Server)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    host = f"127.0.0.1:{server.server_port}"

    with tempfile.TemporaryDirectory() as home:
        env = {k: v for k, v in os.environ.items() if not k.startswith(("XDG_", "KGET_"))}
        env.update(HOME=home, KGET_CONFIG_DIR=os.path.join(home, "config"), KGET_TEST="1")

        def kget(program, *args, stdin=""):
            done = subprocess.run([program, *args], input=stdin, env=env, cwd=home, text=True,
                                  stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=60)
            return done.returncode, done.stdout.strip()

        # The daemon goes on in the background and ends with the D-Bus session.
        subprocess.run(["gnome-keyring-daemon", "--daemonize", "--unlock", "--components=secrets"],
                       input=b"test", env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                       check=True, timeout=30)
        wait_for_keyring(env)

        def use(program, user):
            """Whether `program` downloads with the password that it finds in the keychain."""
            out = os.path.join(home, "out.bin")
            if os.path.exists(out):
                os.remove(out)
            code, text = kget(program, f"webdav://{user}@{host}/{user}.bin", "-O", out)
            if not os.path.exists(out):
                return False, f"exit {code}: {text}"
            with open(out, "rb") as f:
                return code == 0 and f.read() == BODY, f"exit {code}: {text}"

        for program in programs:
            code, text = kget(program, "--credentials", "status")
            check(code == 0 and "unavailable" not in text, f"{kget(program, '--version')[1]}: {text}")

        new, old = programs[0], programs[-1]
        pairs = [("new", new, "new", new)]
        if len(programs) == 2:
            pairs += [("old", old, "new", new), ("new", new, "old", old)]
        for n, (a, first, b, second) in enumerate(pairs):
            user = f"ana{n}"
            target = f"webdav://{user}@{host}"
            print(f"\nsaved by {a}, used by {b}")
            passwords[user] = "senha é 1"
            ok, text = use(second, user)
            check(not ok, "nothing is downloaded before the password is saved", text)
            code, text = kget(first, "--credentials", "add", target, stdin="senha é 1\n")
            check(code == 0, f"{a} saves it", text)
            check(target in kget(second, "--credentials", "list")[1], f"{b} lists it")
            ok, text = use(second, user)
            check(ok, f"{b} downloads with it", text)
            passwords[user] = "outra 2"
            code, text = kget(second, "--credentials", "add", target, stdin="outra 2\n")
            check(code == 0, f"{b} replaces it", text)
            ok, text = use(first, user)
            check(ok, f"{a} downloads with the new one", text)
            code, text = kget(second, "--credentials", "delete", target)
            check(code == 0 and "Deleted" in text, f"{b} deletes it", text)
            check(target not in kget(first, "--credentials", "list")[1], f"{a} no longer lists it")
            ok, text = use(first, user)
            check(not ok, f"{a} no longer finds it", text)

    print(f"\n{failures} failure(s)")
    sys.exit(1 if failures else 0)


if __name__ == "__main__":
    main()
