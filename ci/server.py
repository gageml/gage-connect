"""What the integration tests talk to: a Gage server that keeps sessions in
memory, and the releases of a directory as GitHub serves them.

    server.py PORT RELEASES_DIR VERSION

GET /test/sessions says how many sessions there are, and how many of them are
whole. POST /test/delete deletes them, as the user can in a browser.
"""

import json
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from threading import Lock
from urllib.parse import parse_qs, urlsplit

PORT, RELEASES, VERSION = int(sys.argv[1]), Path(sys.argv[2]), sys.argv[3]
SECRET = "test-secret"

lock = Lock()
sessions = {}
deletion = 0


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def answer(self, status, body=b"", headers=()):
        if not isinstance(body, bytes):
            body = json.dumps(body).encode()
        self.send_response(status)
        for name, value in headers:
            self.send_header(name, value)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        if self.command != "HEAD":
            self.wfile.write(body)

    def handle_request(self):
        url = urlsplit(self.path)
        query = {name: values[0] for name, values in parse_qs(url.query).items()}
        path = url.path.strip("/").split("/")
        body = self.rfile.read(int(self.headers.get("Content-Length", 0)))
        with lock:
            if path[0] == "v1":
                self.gage(path[1:], query, body)
            elif path[0] == "releases":
                self.release(path[1:])
            elif path == ["test", "sessions"]:
                whole = sum(
                    len(content) == attrs["native_size"]
                    for attrs, content in sessions.values()
                )
                self.answer(200, {"sessions": len(sessions), "whole": whole})
            elif path == ["test", "delete"]:
                self.delete_data()
            else:
                self.answer(404)

    do_GET = do_HEAD = do_POST = do_PUT = do_PATCH = do_DELETE = handle_request

    def release(self, path):
        file = RELEASES.joinpath(*path[2:]) if path[:1] == ["download"] else None
        if path == ["latest"]:
            location = f"/releases/tag/v{VERSION}"
            self.answer(302, headers=[("Location", location)])
        elif path[:1] == ["tag"]:
            self.answer(200)
        elif file and file.is_file():
            self.answer(200, file.read_bytes())
        else:
            self.answer(404)

    def delete_data(self):
        global deletion
        count = len(sessions)
        sessions.clear()
        deletion += 1
        self.answer(200, {"sessions": count})

    def gage(self, path, query, body):
        if self.headers.get("Authorization") != f"Bearer {SECRET}":
            return self.answer(401)
        known = self.headers.get("Gage-Deletion")
        if known is not None and int(known) < deletion:
            return self.answer(412)
        key = tuple(path[1:3])
        match self.command, path:
            case "GET", ["auth"]:
                self.answer(200, {"login": "ada"})
            case "DELETE", ["auth"]:
                self.answer(204)
            case "DELETE", ["data"]:
                self.delete_data()
            case "GET", ["sessions"]:
                held = [
                    {"id": key[1], "size": len(content), **attrs}
                    for key, (attrs, content) in sessions.items()
                ]
                self.answer(200, held, [("Gage-Deletion", str(deletion))])
            case "PUT", ["sessions", _, _]:
                content = sessions.get(key, (None, b""))[1]
                if query["restart"] == "true":
                    content = b""
                sessions[key] = (json.loads(body), content)
                self.answer(204)
            case "PATCH", ["sessions", _, _, "content"]:
                attrs, content = sessions[key]
                if int(query["offset"]) != len(content):
                    return self.answer(409, {"size": len(content)})
                content += body
                sessions[key] = (attrs, content)
                self.answer(200, {"size": len(content)})
            case _:
                self.answer(404)

    def log_message(self, *_):
        pass


ThreadingHTTPServer(("127.0.0.1", PORT), Handler).serve_forever()
