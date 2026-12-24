# A stand-in for the model, for `xenonet cells check`: written into the cell
# as root and run there by the cell's user, on the cell's own loopback.
# Claude Code's sandbox is made only when Claude Code runs a command, and it
# runs one when a model asks, so this asks once, for the check's own script,
# and then says it is done. No request leaves the cell and no key is needed.
import http.server
import json
import sys

COMMAND = sys.argv[2]


def events(content, stop):
    start = {"id": "msg_check", "type": "message", "role": "assistant", "model": "claude-opus-5-6", "content": [],
             "stop_reason": None, "stop_sequence": None, "usage": {"input_tokens": 1, "output_tokens": 1}}
    yield "message_start", {"message": start}
    if stop == "tool_use":
        yield "content_block_start", {"index": 0, "content_block": {"type": "tool_use", "id": "toolu_check", "name": "Bash", "input": {}}}
        delta = {"type": "input_json_delta", "partial_json": json.dumps(content)}
    else:
        yield "content_block_start", {"index": 0, "content_block": {"type": "text", "text": ""}}
        delta = {"type": "text_delta", "text": content}
    yield "content_block_delta", {"index": 0, "delta": delta}
    yield "content_block_stop", {"index": 0}
    yield "message_delta", {"delta": {"stop_reason": stop, "stop_sequence": None}, "usage": {"output_tokens": 1}}
    yield "message_stop", {}


class Model(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *args):
        pass

    def answer(self, status, kind, body):
        self.send_response(status)
        self.send_header("content-type", kind)
        self.send_header("content-length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        self.answer(404, "application/json", b"{}")

    def do_POST(self):
        text = self.rfile.read(int(self.headers.get("content-length") or 0))
        if not self.path.startswith("/v1/messages") or "count_tokens" in self.path:
            return self.answer(404, "application/json", b"{}")
        asked = json.loads(text)
        has_bash = any(t.get("name") == "Bash" for t in asked.get("tools") or [])
        ran = b'"tool_result"' in text
        if has_bash and not ran:
            said = events({"command": COMMAND, "description": "Check the sandbox", "timeout": 120000}, "tool_use")
        else:
            said = events("checked", "end_turn")
        lines = "".join("event: %s\ndata: %s\n\n" % (name, json.dumps(dict(body, type=name))) for name, body in said)
        self.answer(200, "text/event-stream", lines.encode())


http.server.ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1])), Model).serve_forever()
