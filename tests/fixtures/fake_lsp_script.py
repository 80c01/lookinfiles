#!/usr/bin/env python3
"""A language server driven by a unit test (rust/lookin/tests/unit/support/fake_lsp.rs), for the tests
of the modules that ask code_intel. Usage: fake_lsp_script.py <dir>.

- initialize is answered with <dir>/caps.json ({"name": ..., "capabilities":
  {...}}), read when the server starts;
- every message received is appended to <dir>/log as one line:
  "<method> <id> <params>" (id "-" for a notification), or
  "response <id> <result>" for the answers to the server's own requests;
- a request whose method is in <dir>/auto.json (read again for each
  request: {"method": result}) is answered at once, an entry
  {"__error__": "message"} with an error; any other request waits;
- the files of <dir>/ctl (taken in name order, then deleted) say what to
  do next: {"reply": id, "result": ...}, {"reply": id, "error": "message"}
  or {"send": message} (a notification or request to the client), by
  the server started last only;
- shutdown is answered with null, exit ends the server."""
import json
import os
import select
import sys

DIR = sys.argv[1]


def load(name, default):
    try:
        with open(os.path.join(DIR, name), encoding="utf-8") as f:
            return json.load(f)
    except (OSError, ValueError):
        return default


def write(msg):
    body = json.dumps(msg, separators=(",", ":")).encode()
    os.write(1, b"Content-Length: %d\r\n\r\n" % len(body) + body)


def log(line):
    with open(os.path.join(DIR, "log"), "a", encoding="utf-8") as f:
        f.write(line + "\n")


def reply(mid, result=None, error=None):
    if error is not None:
        write({"jsonrpc": "2.0", "id": mid, "error": {"code": -32603, "message": error}})
    else:
        write({"jsonrpc": "2.0", "id": mid, "result": result})


def handle(msg):
    method = msg.get("method")
    mid = msg.get("id")
    compact = lambda v: json.dumps(v, separators=(",", ":"))
    if method is None:
        log("response %s %s" % (compact(mid), compact(msg.get("result"))))
        return True
    log("%s %s %s" % (method, "-" if mid is None else compact(mid), compact(msg.get("params"))))
    if mid is None:
        return method != "exit"
    if method == "initialize":
        caps = load("caps.json", {})
        reply(mid, {"capabilities": caps.get("capabilities", {}),
                    "serverInfo": {"name": caps.get("name", "fake-lsp")}})
    elif method == "shutdown":
        reply(mid, None)
    else:
        auto = load("auto.json", {})
        if method in auto:
            answer = auto[method]
            if isinstance(answer, dict) and "__error__" in answer:
                reply(mid, error=answer["__error__"])
            else:
                reply(mid, answer)
    return True


def current():
    try:
        with open(os.path.join(DIR, "current"), encoding="utf-8") as f:
            return f.read() == str(os.getpid())
    except OSError:
        return False


def control():
    if not current():
        return  # a newer server takes the orders
    ctl = os.path.join(DIR, "ctl")
    try:
        names = sorted(os.listdir(ctl))
    except OSError:
        return
    for name in names:
        if not name.endswith(".json"):
            continue
        path = os.path.join(ctl, name)
        try:
            with open(path, encoding="utf-8") as f:
                cmd = json.load(f)
        except (OSError, ValueError):
            continue  # still being written
        os.unlink(path)
        if "send" in cmd:
            write(dict({"jsonrpc": "2.0"}, **cmd["send"]))
        elif "error" in cmd:
            reply(cmd["reply"], error=cmd["error"])
        else:
            reply(cmd["reply"], cmd.get("result"))


def main():
    with open(os.path.join(DIR, "current"), "w", encoding="utf-8") as f:
        f.write(str(os.getpid()))
    buf = b""
    while True:
        ready, _, _ = select.select([0], [], [], 0.01)
        control()
        if not ready:
            continue
        data = os.read(0, 65536)
        if not data:
            return
        buf += data
        while True:
            head, sep, rest = buf.partition(b"\r\n\r\n")
            if not sep:
                break
            length = None
            for line in head.split(b"\r\n"):
                if line.lower().startswith(b"content-length:"):
                    length = int(line.split(b":")[1])
            if length is None or len(rest) < length:
                break
            body, buf = rest[:length], rest[length:]
            if not handle(json.loads(body)):
                return


main()
