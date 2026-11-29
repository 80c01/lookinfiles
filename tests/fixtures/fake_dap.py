#!/usr/bin/env python3
"""Minimal debug adapter for tests/test_dap_client.c: initialize, launch
(asks the client a reverse request runInTerminal, sends initialized),
setBreakpoints (all verified), configurationDone (then stopped on a
breakpoint), threads, stackTrace, scopes, variables, evaluate (the
expression reversed), continue (then output, exited 3 and terminated),
disconnect (exits). Writes "fake-dap ready" on its standard error."""
import json
import sys

seq = 0


def read():
    length = None
    while True:
        line = sys.stdin.buffer.readline()
        if not line:
            return None
        line = line.strip()
        if not line:
            break
        if line.lower().startswith(b"content-length:"):
            length = int(line.split(b":")[1])
    return json.loads(sys.stdin.buffer.read(length))


def write(msg):
    global seq
    seq += 1
    msg["seq"] = seq
    body = json.dumps(msg).encode()
    sys.stdout.buffer.write(b"Content-Length: %d\r\n\r\n" % len(body) + body)
    sys.stdout.buffer.flush()


def respond(req, body=None, success=True, message=None):
    msg = {"type": "response", "request_seq": req["seq"], "command": req["command"], "success": success}
    if body is not None:
        msg["body"] = body
    if message is not None:
        msg["message"] = message
    write(msg)


def event(name, body=None):
    msg = {"type": "event", "event": name}
    if body is not None:
        msg["body"] = body
    write(msg)


sys.stderr.write("fake-dap ready\n")
sys.stderr.flush()
while True:
    req = read()
    if req is None:
        break
    if req.get("type") == "response":
        if req.get("command") == "runInTerminal" and not req.get("success"):
            event("output", {"category": "console", "output": "reverse request refused\n"})
        continue
    cmd = req.get("command")
    args = req.get("arguments") or {}
    if cmd == "initialize":
        respond(req, {"supportsConfigurationDoneRequest": True, "supportsConditionalBreakpoints": True})
    elif cmd == "launch":
        write({"type": "request", "command": "runInTerminal", "arguments": {"args": ["x"]}})
        respond(req)
        event("initialized")
    elif cmd == "setBreakpoints":
        bps = [{"verified": True, "line": b["line"]} for b in args.get("breakpoints", [])]
        respond(req, {"breakpoints": bps})
    elif cmd == "configurationDone":
        respond(req)
        event("stopped", {"reason": "breakpoint", "threadId": 1, "allThreadsStopped": True})
    elif cmd == "threads":
        respond(req, {"threads": [{"id": 1, "name": "main"}]})
    elif cmd == "stackTrace":
        respond(req, {"stackFrames": [
            {"id": 100, "name": "main", "line": 7, "column": 3, "source": {"path": "/p/main.c"}},
            {"id": 101, "name": "_start", "line": 0, "column": 0}]})
    elif cmd == "scopes":
        respond(req, {"scopes": [{"name": "Locals", "variablesReference": 10, "expensive": False}]})
    elif cmd == "variables":
        if args.get("variablesReference") == 10:
            respond(req, {"variables": [
                {"name": "x", "value": "42", "type": "int", "variablesReference": 0},
                {"name": "p", "value": "{...}", "type": "struct pt", "variablesReference": 11}]})
        else:
            respond(req, {"variables": [{"name": "a", "value": "1", "variablesReference": 0}]})
    elif cmd == "evaluate":
        respond(req, {"result": args.get("expression", "")[::-1], "variablesReference": 0})
    elif cmd == "continue":
        respond(req, {"allThreadsContinued": True})
        event("output", {"category": "stdout", "output": "hello\n"})
        event("exited", {"exitCode": 3})
        event("terminated")
    elif cmd == "disconnect":
        respond(req)
        break
    else:
        respond(req, success=False, message="unknown command " + str(cmd))
