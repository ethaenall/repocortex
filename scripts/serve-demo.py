"""Entrypoint embedded in RepoCortex.pyz. Only serve the packaged site."""
import argparse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import mimetypes
from pathlib import Path
import sys
from urllib.parse import urlsplit
import webbrowser
from zipfile import ZipFile


class Site(BaseHTTPRequestHandler):
    def do_GET(self):
        name = urlsplit(self.path).path.lstrip("/") or "index.html"
        if name not in files or name == "__main__.py":
            self.send_error(404)
            return
        data = archive.read(name)
        mime = {".wasm": "application/wasm", ".js": "text/javascript",
                ".woff2": "font/woff2", ".css": "text/css"}
        self.send_response(200)
        self.send_header("Content-Type", mime.get(Path(name).suffix) or
                         mimetypes.guess_type(name)[0] or "application/octet-stream")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def log_message(self, *args):
        pass


parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--no-browser", action="store_true")
parser.add_argument("--port", type=int, default=0)
args = parser.parse_args()
with ZipFile(sys.argv[0]) as archive, ThreadingHTTPServer(("127.0.0.1", args.port), Site) as server:
    files = set(archive.namelist())
    url = "http://127.0.0.1:%d/" % server.server_port
    print("RepoCortex is ready at", url, "  Press Ctrl+C to stop.", flush=True)
    if not args.no_browser:
        webbrowser.open(url)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass
