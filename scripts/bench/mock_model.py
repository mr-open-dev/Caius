#!/usr/bin/env python3
"""A local stand-in for a model server, used to benchmark assistants on the same workload.

It answers the OpenAI chat format (/v1/chat/completions) and the Anthropic messages format
(/v1/messages) with the same fixed reply, streamed the same way. No network, no account, no key.
Every request is counted in the log so the benchmark can check that both tools really asked the model.
"""
import json
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

REPLY = (
    "Hello. This is the same fixed benchmark answer for every assistant under test. "
    "It has a few sentences so that streaming takes a realistic amount of time. "
    "Nothing in it depends on the question, and no real model was used to write it."
)
CHUNK = 12  # characters per streamed piece
PORT = int(sys.argv[1]) if len(sys.argv) > 1 else 8765
LOG = sys.argv[2] if len(sys.argv) > 2 else "mock-requests.log"


def pieces():
    return [REPLY[i : i + CHUNK] for i in range(0, len(REPLY), CHUNK)]


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *args):  # keep the output quiet
        pass

    def _send(self, status, body, ctype="application/json"):
        data = body.encode() if isinstance(body, str) else body
        self.send_response(status)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def _sse(self, events):
        out = "".join(events).encode()
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Content-Length", str(len(out)))
        self.end_headers()
        self.wfile.write(out)

    def do_GET(self):
        self._record("GET")
        if self.path.rstrip("/") in ("/v1/models", "/models"):
            self._send(200, json.dumps({"object": "list", "data": [{"id": "bench-model", "object": "model"}]}))
        else:
            self._send(404, json.dumps({"error": "not found"}))

    def do_POST(self):
        length = int(self.headers.get("Content-Length") or 0)
        raw = self.rfile.read(length) if length else b"{}"
        self._record("POST", raw)
        try:
            body = json.loads(raw or b"{}")
        except ValueError:
            body = {}
        stream = bool(body.get("stream"))
        path = self.path.split("?")[0].rstrip("/")

        if path.endswith("/chat/completions"):
            if not stream:
                self._send(200, json.dumps(openai_full()))
                return
            events = []
            for p in pieces():
                chunk = {"id": "bench", "object": "chat.completion.chunk", "model": "bench-model",
                         "choices": [{"index": 0, "delta": {"content": p}, "finish_reason": None}]}
                events.append("data: " + json.dumps(chunk) + "\n\n")
            last = {"id": "bench", "object": "chat.completion.chunk", "model": "bench-model",
                    "choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}],
                    "usage": {"prompt_tokens": 20, "completion_tokens": 40, "total_tokens": 60}}
            events.append("data: " + json.dumps(last) + "\n\n")
            events.append("data: [DONE]\n\n")
            self._sse(events)
        elif path.endswith("/messages/count_tokens"):
            self._send(200, json.dumps({"input_tokens": 20}))
        elif path.endswith("/messages"):
            if not stream:
                self._send(200, json.dumps(anthropic_full()))
                return
            events = [sse("message_start", {"type": "message_start", "message": {
                "id": "msg_bench", "type": "message", "role": "assistant", "model": "bench-model",
                "content": [], "stop_reason": None, "stop_sequence": None,
                "usage": {"input_tokens": 20, "output_tokens": 1}}}),
                sse("content_block_start", {"type": "content_block_start", "index": 0,
                                            "content_block": {"type": "text", "text": ""}})]
            for p in pieces():
                events.append(sse("content_block_delta", {"type": "content_block_delta", "index": 0,
                                                          "delta": {"type": "text_delta", "text": p}}))
            events.append(sse("content_block_stop", {"type": "content_block_stop", "index": 0}))
            events.append(sse("message_delta", {"type": "message_delta",
                                                "delta": {"stop_reason": "end_turn", "stop_sequence": None},
                                                "usage": {"output_tokens": 40}}))
            events.append(sse("message_stop", {"type": "message_stop"}))
            self._sse(events)
        else:
            self._send(404, json.dumps({"error": "not found"}))

    def _record(self, method, raw=b""):
        # Only the path and the request size are logged, not the prompt.
        with open(LOG, "a") as f:
            f.write(f"{method} {self.path.split('?')[0]} {len(raw)}\n")


def sse(event, data):
    return f"event: {event}\ndata: {json.dumps(data)}\n\n"


def openai_full():
    return {"id": "bench", "object": "chat.completion", "model": "bench-model",
            "choices": [{"index": 0, "message": {"role": "assistant", "content": REPLY}, "finish_reason": "stop"}],
            "usage": {"prompt_tokens": 20, "completion_tokens": 40, "total_tokens": 60}}


def anthropic_full():
    return {"id": "msg_bench", "type": "message", "role": "assistant", "model": "bench-model",
            "content": [{"type": "text", "text": REPLY}], "stop_reason": "end_turn", "stop_sequence": None,
            "usage": {"input_tokens": 20, "output_tokens": 40}}


if __name__ == "__main__":
    ThreadingHTTPServer(("127.0.0.1", PORT), Handler).serve_forever()
