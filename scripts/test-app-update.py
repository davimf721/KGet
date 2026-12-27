#!/usr/bin/env python3
"""Updates the open desktop app for real, on Windows and Linux (KGE-148).

    python3 scripts/test-app-update.py --old-version 1.9.1 --files <folder> <round>...

Rounds: standalone, app-alone, and appimage, deb (Linux) or msi, scoop
(Windows), and on Windows the same with "-browser": the extension is on, so
the browser keeps a `kget native-host` of the installation running. <folder> has this checkout built as --old-version: kget and
kget-gui (.exe), and the .AppImage, .deb or .msi with them. The update goes to
the latest GitHub release.

Each round installs the old version, opens the app and does what the app does
when someone clicks Update: it runs the update with --wait-pid, writes
"install" and quits. Then the new version has to be in place and the app open
again. Before that, in the same installation, the updates that must fail: a
wrong SHA-256, no permission, and an app that does not quit. After each one
the old version still has to work.

It installs and removes programs: it runs only on CI. On Linux run it as a
normal user with sudo and no password, in a session with X and D-Bus. On
Windows it needs an elevated shell, and --mesa with the folder of a software
OpenGL (the runners have no GPU).

Not covered: the buttons (the test writes to the engine itself), closing the
password or permission window (there is no window on CI), and a daemon in use.
"""

import argparse
import contextlib
import functools
import http.server
import json
import os
import queue
import re
import shutil
import signal
import struct
import subprocess
import sys
import tempfile
import threading
import time
import urllib.request
from pathlib import Path

REPO = "davimf721/KGet"
WINDOWS = os.name == "nt"
EXE = ".exe" if WINDOWS else ""
TITLE = "KGet Downloader"
FIREFOX_ID = "kget@davimf721.github.io"
MESA_FILES = ("opengl32.dll", "libgallium_wgl.dll", "libglapi.dll")
failures = 0


def check(ok, what):
    global failures
    print(f"{'ok:    ' if ok else 'FAILED:'} {what}", flush=True)
    if not ok:
        failures += 1
    return ok


def wait_until(done, seconds, pause=0.2):
    end = time.monotonic() + seconds
    while True:
        value = done()
        if value or time.monotonic() > end:
            return value
        time.sleep(pause)


def run(*command, ok=True, **options):
    command = [str(c) for c in command]
    r = subprocess.run(command, capture_output=True, text=True, errors="replace", timeout=600, **options)
    if ok and r.returncode != 0:
        raise RuntimeError(f"{command} exited with {r.returncode}\n{r.stdout}{r.stderr}")
    return r


def sudo(*command, **options):
    return run("sudo", *command, **options)


def powershell(script, **options):
    # Windows PowerShell, without the modules of PowerShell 7.
    env = {k: v for k, v in os.environ.items() if k.upper() != "PSMODULEPATH"}
    return run("powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", script, env=env, **options)


def version_of(program):
    try:
        r = run(program, "--version", ok=False)
    except (OSError, subprocess.TimeoutExpired) as e:
        return f"does not run: {e}"
    words = r.stdout.split()
    return words[-1] if r.returncode == 0 and words else f"exit {r.returncode}: {r.stdout}{r.stderr}"


def apps():
    """The desktop apps that are open: {pid: executable}. Not the updates."""
    found = {}
    if WINDOWS:
        text = powershell(
            "ConvertTo-Json @(Get-CimInstance Win32_Process -Filter \"Name LIKE 'kget%gui.exe'\" |"
            " Select-Object ProcessId, ExecutablePath, CommandLine)"
        ).stdout
        for p in json.loads(text or "[]"):
            if p["ExecutablePath"] and "--update-app" not in (p["CommandLine"] or ""):
                found[p["ProcessId"]] = p["ExecutablePath"]
        return found
    for entry in Path("/proc").iterdir():
        if not entry.name.isdigit():
            continue
        try:
            exe = os.readlink(entry / "exe")
            command = (entry / "cmdline").read_bytes()
        except OSError:
            continue  # another user's, or it ended
        if Path(exe).name.startswith("kget-gui") and b"--update-app" not in command:
            found[int(entry.name)] = f"/proc/{entry.name}/exe"
    return found


def has_window(pid):
    if WINDOWS:
        r = powershell(f"(Get-Process -Id {pid}).MainWindowTitle", ok=False)
        return r.stdout.strip() == TITLE
    # Only one app is open at a time, and its window goes with it.
    return f'"{TITLE}"' in run("xwininfo", "-root", "-tree", ok=False).stdout


def end_process(pid):
    with contextlib.suppress(OSError):
        os.kill(pid, signal.SIGTERM)  # on Windows it ends the process


class Releases:
    """Answers "what is the latest release?" from this machine.

    The runners share addresses, and GitHub limits anonymous requests from
    each one. The files always come from the real release. In /wrong, every
    file but the SHA256SUMS is another file of the release, so its SHA-256
    does not match."""

    def __init__(self):
        headers = {"Accept": "application/vnd.github+json", "User-Agent": "kget-ci"}
        if token := os.environ.pop("GITHUB_TOKEN", None):
            headers["Authorization"] = f"Bearer {token}"
        url = f"https://api.github.com/repos/{REPO}/releases/latest"
        release = json.loads(download(url, headers))
        self.version = release["tag_name"].removeprefix("v")
        good = json.dumps(release).encode()
        files = [a for a in release["assets"] if not a["name"].startswith("SHA256SUMS")]
        smallest = min(files, key=lambda a: a["size"])
        for a in files:
            a["browser_download_url"] = smallest["browser_download_url"]
        answers = {"/right": good, "/wrong": json.dumps(release).encode()}

        class Handler(http.server.BaseHTTPRequestHandler):
            def do_GET(self):
                body = answers.get(self.path)
                self.send_response(200 if body else 404)
                self.send_header("Content-Length", str(len(body or b"")))
                self.end_headers()
                self.wfile.write(body or b"")

            def log_message(self, *_):
                pass

        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.url = f"http://127.0.0.1:{server.server_port}"

    @functools.cache
    def sums(self, version):
        base = f"https://github.com/{REPO}/releases/download/v{version}"
        text = download(f"{base}/SHA256SUMS-{version}.txt").decode()
        return {name.lstrip("*"): digest for digest, name in map(str.split, text.strip().splitlines())}


def download(url, headers=None):
    for left in (2, 1, 0):
        try:
            with urllib.request.urlopen(urllib.request.Request(url, headers=headers or {}), timeout=60) as r:
                return r.read()
        except OSError:
            if not left:
                raise
            time.sleep(5)


class Engine:
    """`kget update --wait-pid` or `kget-gui --update-app`, as the app runs it."""

    def __init__(self, command, env, cwd):
        self.process = subprocess.Popen(
            [str(c) for c in command], env=env, cwd=cwd, text=True, encoding="utf-8",
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
        )
        self.lines = queue.Queue()
        threading.Thread(target=self._read, daemon=True).start()

    def _read(self):
        for line in self.process.stdout:
            self.lines.put(json.loads(line))
        self.lines.put(None)

    def last_event(self, seconds=300):
        """`update_ready`, or the last one before the output closes. On
        Windows a copy goes on with it after this process ends."""
        end = time.monotonic() + seconds
        last = {}
        while (left := end - time.monotonic()) > 0:
            try:
                event = self.lines.get(timeout=left)
            except queue.Empty:
                break
            if event is None:
                return last
            if event["event"] != "progress":
                print(f"    | {json.dumps(event)}", flush=True)
            last = event
            if event["event"] == "update_ready":
                return last
        return {"event": "timeout", "after": last}

    def install(self):
        self.process.stdin.write("install\n")
        self.process.stdin.flush()

    def close(self):
        with contextlib.suppress(OSError):
            self.process.stdin.close()
        with contextlib.suppress(subprocess.TimeoutExpired):
            self.process.wait(10)


class Extension:
    """`kget native-host`, as the browser keeps it while the extension is on."""

    def __init__(self, kget, env):
        self.process = subprocess.Popen(
            [str(kget), "native-host", "manifest.json", FIREFOX_ID], env=env,
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
            # A hidden console of its own, as browsers do. Windows Installer
            # closes it with a Ctrl+C, which every program of the console gets.
            creationflags=subprocess.CREATE_NO_WINDOW if WINDOWS else 0,
        )

    def answers(self):
        """It is not only open: it answers the extension."""
        message = json.dumps({"id": 1, "type": "ping"}).encode()
        try:
            self.process.stdin.write(struct.pack("=I", len(message)) + message)
            self.process.stdin.flush()
            size = struct.unpack("=I", self.process.stdout.read(4))[0]
            return json.loads(self.process.stdout.read(size))["id"] == 1
        except (OSError, struct.error):
            return False

    def close(self):
        with contextlib.suppress(OSError):
            self.process.stdin.close()
        try:
            self.process.wait(10)
        except subprocess.TimeoutExpired:
            self.process.kill()
            self.process.wait()


class Round:
    """One installation. Subclasses say how it is installed."""

    title = ""
    # Refused before the app is asked to quit, or by the installer after it?
    refused_early = True
    wrong_checksum_early = True
    tries_open_app = False
    alone = False
    own_folder = True  # the update must leave no other file in it
    browser = False
    browser_refused = None  # the code, if it cannot update with the extension on

    def __init__(self, options, releases, work):
        self.files, self.old, self.mesa = options.files, options.old_version, options.mesa
        self.releases, self.new = releases, releases.version
        self.work = work
        self.folder = work / "app"
        self.config, self.runtime = work / "c", work / "r"
        for folder in (self.folder, self.config, self.runtime):
            folder.mkdir()
        self.env = {k: v for k, v in os.environ.items() if not k.startswith(("KGET_", "APPIMAGE", "APPDIR"))}
        self.env |= {
            "KGET_CONFIG_DIR": str(self.config),
            "KGET_RUNTIME_DIR": str(self.runtime),
            "KGET_KEYCHAIN": "off",
        }
        self.gui = self.folder / f"kget-gui{EXE}"
        self.kget = self.folder / f"kget{EXE}"

    # ---- What a subclass may change

    def install_old(self):
        raise NotImplementedError

    @contextlib.contextmanager
    def no_permission(self):
        """The folder of the app cannot be written."""
        if WINDOWS:
            # Everyone, administrators too: no new files or folders.
            run("icacls", self.folder, "/deny", "*S-1-1-0:(WD,AD)")
        else:
            sudo("chown", "root", self.folder)
        try:
            yield
        finally:
            if WINDOWS:
                run("icacls", self.folder, "/remove:d", "*S-1-1-0")
            else:
                sudo("chown", str(os.getuid()), self.folder)

    @contextlib.contextmanager
    def wrong_checksum(self):
        yield "wrong"

    def offer_new(self):
        """Makes the new version available, where it is not from the start."""

    def other_failures(self):
        """Those of this kind of installation only."""

    def during_update(self):
        """Called again and again while the new version is put in place."""

    def remove(self):
        pass

    def programs(self):
        return [self.gui] if self.alone else [self.gui, self.kget]

    def engine_command(self, pid):
        if self.alone:
            return [self.gui, "--update-app", "--wait-pid", pid, "--relaunch"]
        return [self.kget, "update", "--jsonl", "--wait-pid", pid, "--relaunch"]

    # ---- Steps

    def add_mesa(self, folder):
        for name in MESA_FILES if self.mesa else ():
            if (self.mesa / name).is_file() and not (folder / name).exists():
                shutil.copy(self.mesa / name, folder)

    def listing(self):
        return sorted(p.name for p in self.folder.iterdir())

    def versions(self):
        return [version_of(p) for p in self.programs()]

    def is_at(self, version):
        found = self.versions()
        names = ", ".join(p.name for p in self.programs())
        check(all(v == version for v in found), f"{names}: {', '.join(found)} (expected {version})")

    def open_app(self):
        log = open(self.work / "gui.log", "ab")
        self.app = subprocess.Popen([str(self.gui)], env=self.env, cwd=self.folder, stdout=log, stderr=log)
        pid = self.wait_for_app()
        if pid is None:
            raise RuntimeError(f"the app did not open\n{(self.work / 'gui.log').read_text(errors='replace')}")
        return pid

    def wait_for_app(self, seconds=90):
        """The pid of the app once its window is open."""
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            for pid in apps():
                if has_window(pid):
                    return pid
            time.sleep(0.5)
        return None

    def quit_app(self, pid):
        end_process(pid)
        # Until this process collects it, Linux says that it is running.
        with contextlib.suppress(subprocess.TimeoutExpired):
            self.app.wait(20)
        if not wait_until(lambda: pid not in apps(), 20):
            raise RuntimeError("the app did not quit")

    def close_all(self):
        for pid in apps():
            end_process(pid)
        with contextlib.suppress(subprocess.TimeoutExpired, AttributeError):
            self.app.wait(20)
        if not wait_until(lambda: not apps(), 20):
            raise RuntimeError(f"still open: {apps()}")

    def start_update(self, pid, answer):
        for name in ("update-result.json", "update.log"):
            (self.config / name).unlink(missing_ok=True)
        env = self.env | {"KGET_UPDATE_URL": f"{self.releases.url}/{answer}"}
        return Engine(self.engine_command(pid), env, self.folder)

    def result(self, seconds):
        """(updated, code). The app that opens next removes the result once it
        has shown it, so the log counts too."""

        def read():
            self.during_update()
            with contextlib.suppress(OSError, ValueError):
                r = json.loads((self.config / "update-result.json").read_text(encoding="utf-8"))
                return r["updated"], r.get("code")
            with contextlib.suppress(OSError):
                log = (self.config / "update.log").read_text(encoding="utf-8")
                if f"\nupdated to {self.new}\n" in log:
                    return True, None
                if m := re.search(r"^not updated: .*\((\w+)\)$", log, re.M):
                    return False, m[1]
                if "the app did not quit" in log:
                    return False, "update_app_open"
            return None

        found = wait_until(read, seconds) or (None, "no result")
        with contextlib.suppress(OSError):
            for line in (self.config / "update.log").read_text(encoding="utf-8").splitlines():
                print(f"    | {line}", flush=True)
        return found

    def reopened(self, version):
        pid = self.wait_for_app()
        if check(pid is not None, "the app opened again, with its window"):
            found = version_of(apps().get(pid, "gone"))
            check(found == version, f"the open app is {found} (expected {version})")

    def nothing_left(self, before):
        if not self.own_folder:
            return
        same = wait_until(lambda: self.listing() == before, 15)
        check(same, f"no other file in the folder of the app ({', '.join(self.listing())})")

    def fails(self, what, answer, code, early, quits=True):
        print(f"-- {what}", flush=True)
        before = self.listing()
        pid = self.open_app()
        engine = self.start_update(pid, answer)
        event = engine.last_event()
        if early:
            check(event.get("code") == code, f"refused with {event.get('code')} (expected {code})")
            check(pid in apps() and has_window(pid), "the app is still open")
        elif check(event["event"] == "update_ready", "ready to install"):
            engine.install()
            if quits:
                self.quit_app(pid)
            updated, got = self.result(300)
            check(updated is False and got == code, f"not updated: {got} (expected {code})")
            if quits:
                self.reopened(self.old)
            else:
                check(list(apps()) == [pid] and has_window(pid), "the same app is still open")
        engine.close()
        self.is_at(self.old)
        self.nothing_left(before)
        self.close_all()

    def updates(self):
        print("-- the update", flush=True)
        before = self.listing()
        pid = self.open_app()
        engine = self.start_update(pid, "right")
        event = engine.last_event()
        if check(event["event"] == "update_ready", "ready to install"):
            self.is_at(self.old)
            engine.install()
            time.sleep(2)
            check(self.result(0)[0] is None and pid in apps(), "it waits for the app to quit")
            self.quit_app(pid)
            updated, code = self.result(300)
            check(updated is True, f"updated ({code or 'no error'})")
            self.reopened(self.new)
        engine.close()
        self.is_at(self.new)
        self.nothing_left(before)
        self.close_all()

    def updates_with_extension(self):
        print("-- the update, with the browser extension on", flush=True)
        extension = Extension(self.kget, self.env)
        try:
            check(extension.answers(), "kget native-host answers")
            pid = self.open_app()
            engine = self.start_update(pid, "right")
            if check(engine.last_event()["event"] == "update_ready", "ready to install"):
                engine.install()
                self.quit_app(pid)
                updated, code = self.result(300)
                print(f"    kget native-host still answers: {extension.answers()}", flush=True)
                if self.browser_refused:
                    good = updated is False and code == self.browser_refused
                    check(good, f"updated: {updated}, {code} (expected False, {self.browser_refused})")
                else:
                    good = updated is True and code in (None, "update_restart")
                    check(good, f"updated: {updated}, {code} (expected True)")
                version = self.new if updated else self.old
                self.reopened(version)
                self.is_at(version)
            engine.close()
        finally:
            extension.close()
        self.close_all()

    def play(self):
        print(f"== {self.title}", flush=True)
        try:
            self.install_old()
            self.is_at(self.old)
            if self.browser:
                self.offer_new()
                self.updates_with_extension()
            elif not self.alone:
                self.other_failures()
                with self.wrong_checksum() as answer:
                    code = "update_bad_checksum" if self.wrong_checksum_early else "update_failed"
                    self.fails("a wrong SHA-256", answer, code, self.wrong_checksum_early)
                with self.no_permission() as skipped:
                    if skipped:
                        print(f"-- no permission: not tested, {skipped}", flush=True)
                    else:
                        self.fails("no permission", "right", "update_no_permission", self.refused_early)
                if self.tries_open_app:
                    self.fails("an app that does not quit", "right", "update_app_open", False, quits=False)
            if not self.browser or self.browser_refused:
                self.updates()
        except Exception as e:  # the other rounds still run
            check(False, f"{self.title}: {type(e).__name__}: {e}")
        finally:
            for pid in apps():
                end_process(pid)
            time.sleep(1)
            self.remove()


class Standalone(Round):
    title = "kget-gui and kget copied by hand"
    tries_open_app = True

    def install_old(self):
        for program in self.programs():
            shutil.copy(self.files / program.name, program)
            program.chmod(0o755)
        self.add_mesa(self.folder)


class AppAlone(Standalone):
    """The kget of the release must not take the place of the app."""

    title = "kget-gui copied by hand, without kget"
    alone = True


class AppImage(Round):
    title = "AppImage"

    def __init__(self, *args):
        super().__init__(*args)
        self.gui = self.folder / "KGet.AppImage"

    def programs(self):
        return [self.gui]

    def engine_command(self, pid):
        return [self.gui, "--update-app", "--wait-pid", pid, "--relaunch"]

    def install_old(self):
        shutil.copy(self.files / f"KGet-{self.old}-x86_64.AppImage", self.gui)
        self.gui.chmod(0o755)


class Deb(Round):
    title = ".deb"
    refused_early = False
    own_folder = False  # /usr/bin
    RULE = "/etc/polkit-1/localauthority/50-local.d/kget-test.pkla"

    def __init__(self, *args):
        super().__init__(*args)
        self.gui, self.kget = Path("/usr/bin/kget-gui"), Path("/usr/bin/kget")

    def install_old(self):
        self.answer("yes")
        sudo("apt-get", "install", "-y", "--no-install-recommends", self.files / f"kget_{self.old}_amd64.deb")

    def answer(self, result):
        """What polkit says instead of asking for the password."""
        rule = (
            "[KGet test]\nIdentity=unix-user:*\nAction=org.freedesktop.policykit.exec\n"
            + "".join(f"Result{who}={result}\n" for who in ("Any", "Inactive", "Active"))
        )
        run("sudo", "tee", self.RULE, input=rule)
        expected = 0 if result == "yes" else 127
        asked = wait_until(lambda: run("pkexec", "true", ok=False).returncode == expected, 20)
        if not asked:
            r = run("pkexec", "true", ok=False)
            raise RuntimeError(f"pkexec exits with {r.returncode}, not {expected}: {r.stderr}")

    @contextlib.contextmanager
    def no_permission(self):
        self.answer("no")
        try:
            yield
        finally:
            self.answer("yes")

    def remove(self):
        sudo("apt-get", "remove", "-y", "kget", ok=False)
        sudo("rm", "-f", self.RULE)


class Msi(Round):
    title = "Windows installer"
    refused_early = False

    def __init__(self, *args):
        super().__init__(*args)
        self.folder = Path(os.environ["ProgramFiles"]) / "KGet"
        self.gui, self.kget = self.folder / "kget-gui.exe", self.folder / "kget.exe"

    def install_old(self):
        if self.folder.exists():
            raise RuntimeError(f"{self.folder} is already there")
        run("msiexec", "/i", self.files / "KGet-old.msi", "/qn", "/norestart")
        self.add_mesa(self.folder)

    @contextlib.contextmanager
    def no_permission(self):
        """The policy of a company that forbids installers. The runner is an
        administrator, so Windows has no question to refuse."""
        key = r"HKLM\SOFTWARE\Policies\Microsoft\Windows\Installer"
        run("reg", "add", key, "/v", "DisableMSI", "/t", "REG_DWORD", "/d", "2", "/f")
        try:
            yield
        finally:
            run("reg", "delete", key, "/v", "DisableMSI", "/f")

    def remove(self):
        powershell(
            r"Get-ChildItem HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall | Get-ItemProperty |"
            " Where-Object DisplayName -eq 'KGet' | ForEach-Object {"
            " Start-Process msiexec -Wait -ArgumentList '/x', $_.PSChildName, '/qn', '/norestart' }",
            ok=False,
        )
        shutil.rmtree(self.folder, ignore_errors=True)


class Scoop(Round):
    """With a bucket of its own, filled from packaging/scoop, so that it does
    not depend on when the real bucket gets a release."""

    title = "Scoop"
    wrong_checksum_early = False  # Scoop checks its files itself
    own_folder = False  # each version has a new one

    def __init__(self, *args):
        super().__init__(*args)
        self.scoop = self.work / "scoop"
        self.app_dir = self.scoop / "apps" / "kget"
        self.folder = self.app_dir / "current"
        self.gui, self.kget = self.folder / "kget-gui.exe", self.folder / "kget.exe"
        self.bucket = self.work / "bucket"
        self.env["SCOOP"] = str(self.scoop)
        self.env["PATH"] = f"{self.scoop / 'shims'};{self.env.get('PATH') or os.environ['PATH']}"

    def release(self, version, right=True):
        sums = self.releases.sums(version)
        text = (Path(__file__).parent.parent / "packaging/scoop/kget.json").read_text(encoding="utf-8")
        for name, value in {
            "VERSION": version,
            "TAG": f"v{version}",
            "EXE_SHA256": sums[f"kget-{version}-windows-x64.exe"] if right else "0" * 64,
            "GUI_EXE_SHA256": sums[f"kget-{version}-windows-x64-gui.exe"],
        }.items():
            text = text.replace(f"@{name}@", value)
        (self.bucket / "bucket").mkdir(parents=True, exist_ok=True)
        (self.bucket / "bucket" / "kget.json").write_text(text, encoding="utf-8")
        git = ["git", "-C", self.bucket, "-c", "user.name=ci", "-c", "user.email=ci@localhost"]
        run(*git, "add", "-A")
        run(*git, "commit", "--quiet", "--allow-empty", "-m", f"{version} {right}")

    def do(self, *arguments):
        env = {k: v for k, v in self.env.items() if k.upper() != "PSMODULEPATH"}
        script = f"& '{self.scoop / 'shims' / 'scoop.ps1'}' {' '.join(map(str, arguments))}"
        r = run("powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", script, env=env, ok=False)
        print("".join(f"    | {line}\n" for line in (r.stdout + r.stderr).splitlines()), end="", flush=True)

    def install_old(self):
        installer = self.work / "install-scoop.ps1"
        installer.write_bytes(download("https://get.scoop.sh"))
        powershell(f"& '{installer}' -RunAsAdmin -ScoopDir '{self.scoop}'")
        run("git", "init", "--quiet", self.bucket)
        self.release(self.old)
        self.do("bucket", "add", "kget", self.bucket.as_uri())
        self.do("install", "kget/kget")
        for program in self.programs():
            shutil.copy(self.files / program.name, program)
        self.add_mesa(self.folder)

    def offer_new(self):
        self.release(self.new)

    def other_failures(self):
        # The bucket still has only the old version.
        self.fails("a bucket without the new version", "right", "update_scoop_behind", False)

    @contextlib.contextmanager
    def wrong_checksum(self):
        self.release(self.new, right=False)
        try:
            yield "right"
        finally:
            self.offer_new()

    @contextlib.contextmanager
    def no_permission(self):
        yield "Scoop installs in the folder of the user"

    def during_update(self):
        # The new version opens from a new folder, without the OpenGL.
        new = self.app_dir / self.new
        if new.is_dir():
            self.add_mesa(new)

    def remove(self):
        self.do("uninstall", "kget")


def with_extension(base, refused=None):
    title = f"{base.title}, with the browser extension on"
    return type(f"{base.__name__}Browser", (base,), {"title": title, "browser": True, "browser_refused": refused})


ROUNDS = {"standalone": Standalone, "app-alone": AppAlone}
if WINDOWS:
    ROUNDS |= {
        "msi": Msi,
        "scoop": Scoop,
        "standalone-browser": with_extension(Standalone),
        "msi-browser": with_extension(Msi),
        # Scoop updates no program that is running.
        "scoop-browser": with_extension(Scoop, "update_in_use"),
    }
else:
    ROUNDS |= {"appimage": AppImage, "deb": Deb}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--old-version", required=True)
    parser.add_argument("--files", type=Path, required=True)
    parser.add_argument("--mesa", type=Path)
    parser.add_argument("rounds", nargs="+", choices=ROUNDS)
    options = parser.parse_args()
    if os.environ.get("CI") != "true" or not (WINDOWS or sys.platform == "linux"):
        sys.exit("This installs and removes KGet on the machine: it runs only on CI, on Windows or Linux.")
    options.files = options.files.resolve()
    options.mesa = options.mesa and options.mesa.resolve()
    if apps():
        sys.exit(f"KGet is already open: {apps()}")

    def number(version):
        return tuple(map(int, version.split(".")))

    releases = Releases()
    if number(releases.version) <= number(options.old_version):
        sys.exit(f"the latest release, {releases.version}, is not newer than {options.old_version}")
    print(f"Updating {options.old_version} to {releases.version}")
    for name in options.rounds:
        # A short path: on Linux a socket goes in there.
        with tempfile.TemporaryDirectory(prefix="ku", ignore_cleanup_errors=True) as work:
            ROUNDS[name](options, releases, Path(work).resolve()).play()
    if failures:
        print(f"::error::{failures} check(s) of the app update failed")
        sys.exit(1)
    print("All app update checks passed")


if __name__ == "__main__":
    main()
