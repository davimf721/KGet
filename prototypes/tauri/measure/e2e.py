"""Runs the prototype through e2e.js against a slow local server:
python3 e2e.py <binary>. Uses a temporary config and download folder."""
import hashlib, http.server, json, os, pathlib, subprocess, sys, tempfile, threading, time

DATA = os.urandom(1 << 20) * 6  # 6 MB, at about 2 MB/s per connection


class Slow(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *args):
        pass

    def do_HEAD(self):
        self.reply(False)

    def do_GET(self):
        self.reply(True)

    def reply(self, body):
        if "missing" in self.path:
            self.send_response(404)
            self.send_header("Content-Length", "0")
            return self.end_headers()
        first, last = 0, len(DATA) - 1
        asked = self.headers.get("Range")
        if asked:
            a, b = asked.removeprefix("bytes=").split("-")
            first, last = int(a), int(b) if b else last
        self.send_response(206 if asked else 200)
        if asked:
            self.send_header("Content-Range", f"bytes {first}-{last}/{len(DATA)}")
        self.send_header("Accept-Ranges", "bytes")
        self.send_header("ETag", '"1"')
        self.send_header("Content-Length", str(last - first + 1))
        self.end_headers()
        try:
            while body and first <= last:
                end = min(first + 32768, last + 1)
                self.wfile.write(DATA[first:end])
                first = end
                time.sleep(0.05)
        except OSError:
            pass  # paused or cancelled


server = http.server.ThreadingHTTPServer(("127.0.0.1", 18128), Slow)
server.daemon_threads = True
server.handle_error = lambda *args: None  # connections cut by a pause
threading.Thread(target=server.serve_forever, daemon=True).start()
with tempfile.TemporaryDirectory(prefix="kget-e2e-", ignore_cleanup_errors=True) as work:
    folder = pathlib.Path(work, "downloads")
    folder.mkdir()
    env = os.environ | {
        "KGET_CONFIG_DIR": work,
        "KGET_PROTO_SCRIPT": str(pathlib.Path(__file__).with_name("e2e.js").resolve()),
    }
    pathlib.Path(work, "config.json").write_text(json.dumps({"gui": {"download_dir": str(folder)}}))
    run = subprocess.run([sys.argv[1]], env=env, capture_output=True, text=True, timeout=120)
    print(run.stdout, run.stderr)
    if run.returncode:
        sys.exit(run.returncode)
    names = sorted(p.name for p in folder.iterdir())
    print("files:", names)
    saved = hashlib.sha256((folder / "slow.bin").read_bytes()).digest()
    if saved != hashlib.sha256(DATA).digest():
        sys.exit("slow.bin differs from the server's file after pause and resume")
    print("ok: the paused and resumed file is identical")
