#!/usr/bin/env python3
"""Serve the production UI with the in-memory stress fixture on loopback."""
import os
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, urlsplit

ROOT = Path(__file__).resolve().parents[1]
APP_SCRIPT = '<script src="app.js"></script>'


class Handler(SimpleHTTPRequestHandler):
    def __init__(self, *args, **kwargs):
        super().__init__(*args, directory=str(ROOT), **kwargs)

    def translate_path(self, path):
        candidate = Path(super().translate_path(path)).resolve()
        if any(folder in candidate.parents or candidate == folder
               for folder in (ROOT / "ui", ROOT / "stress")):
            return str(candidate)
        return str(ROOT / "stress" / ".missing-resource")

    def do_GET(self):
        url = urlsplit(self.path)
        if url.path == "/":
            self.send_response(302)
            self.send_header("Location", "/stress/" + ("?" + url.query if url.query else ""))
            self.end_headers()
            return
        if url.path == "/ui/index.html" and parse_qs(url.query).get("stress") == ["1"]:
            source = (ROOT / "ui" / "index.html").read_text(encoding="utf-8")
            if APP_SCRIPT not in source:
                self.send_error(500, "Production app script tag changed")
                return
            mock = '<script src="/stress/mock-tauri.js"></script>'
            data = source.replace(APP_SCRIPT, mock + APP_SCRIPT, 1).encode("utf-8")
            self.send_response(200)
            self.send_header("Content-Type", "text/html; charset=utf-8")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)
            return
        super().do_GET()


if __name__ == "__main__":
    port = int(os.environ.get("STRESS_PORT", "4173"))
    with ThreadingHTTPServer(("127.0.0.1", port), Handler) as server:
        print(f"Stress harness: http://127.0.0.1:{port}/stress/", flush=True)
        server.serve_forever()
