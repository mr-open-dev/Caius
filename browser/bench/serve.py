"""Serves a folder of saved pages for the benchmark, with a queue of 256 waiting connections.
The default queue of Python's http.server (5) overflows when a browser opens many connections at once,
and each dropped connection then waits a second. That would measure the test server, not the browser.
Usage: python3 serve.py <folder> [port]"""
import functools
import sys
from http.server import ThreadingHTTPServer, SimpleHTTPRequestHandler


class Server(ThreadingHTTPServer):
    request_queue_size = 256
    daemon_threads = True


if __name__ == "__main__":
    folder = sys.argv[1]
    port = int(sys.argv[2]) if len(sys.argv) > 2 else 8099
    handler = functools.partial(SimpleHTTPRequestHandler, directory=folder)
    Server(("127.0.0.1", port), handler).serve_forever()
