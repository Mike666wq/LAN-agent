#!/usr/bin/env python3
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import urlsplit

FILES = {'/proxy.pac': 'application/x-ns-proxy-autoconfig',
         '/client-upstream.yaml': 'application/yaml'}


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        self.do_HEAD(body=True)

    def do_HEAD(self, body=False):
        path = urlsplit(self.path).path
        if path not in FILES:
            return self.send_error(404)
        try:
            data = Path('/opt/pac' + path).read_bytes()
        except OSError:
            return self.send_error(503)
        self.send_response(200)
        self.send_header('Content-Type', FILES[path])
        self.send_header('Cache-Control', 'no-store')
        self.send_header('Content-Length', str(len(data)))
        self.end_headers()
        if body:
            self.wfile.write(data)


if __name__ == '__main__':
    with ThreadingHTTPServer(('192.168.31.60', 8080), Handler) as server:
        server.serve_forever()
