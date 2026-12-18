#!/usr/bin/env python3
"""Minimal language server for the lsp_client suite
(rust/lookin/tests/unit/code/lsp_client.rs): answers initialize,
definition (one location at the position asked + 1 line), hover (the text of
the last didOpen / didChange of the document), executeCommand (asks the
client to apply an edit, answers whether it did), asks the client one request,
and exits on "exit". Usage: fake_lsp.py [--crash-on-definition]"""
import json
import sys

docs = {}
pending_exec = None
crash = "--crash-on-definition" in sys.argv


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
    body = json.dumps(msg).encode()
    sys.stdout.buffer.write(b"Content-Length: %d\r\n\r\n" % len(body) + body)
    sys.stdout.buffer.flush()


while True:
    msg = read()
    if msg is None:
        break
    method = msg.get("method")
    mid = msg.get("id")
    if method == "initialize":
        write({"jsonrpc": "2.0", "id": mid, "result": {
            "capabilities": {"definitionProvider": True, "hoverProvider": True,
                             "workspaceSymbolProvider": True,
                             "completionProvider": {"triggerCharacters": [".", ">"]},
                             "renameProvider": {"prepareProvider": True},
                             "signatureHelpProvider": {"triggerCharacters": ["("]}},
            "serverInfo": {"name": "fake-lsp"}}})
    elif method == "initialized":
        write({"jsonrpc": "2.0", "id": "srv1", "method": "window/workDoneProgress/create",
               "params": {"token": "t"}})
        write({"jsonrpc": "2.0", "id": 0, "method": "workspace/configuration",
               "params": {"items": [{"section": "python"}, {"section": "pyright"}]}})
    elif method == "workspace/didChangeConfiguration":
        pass
    elif method == "textDocument/didOpen":
        docs[msg["params"]["textDocument"]["uri"]] = msg["params"]["textDocument"]["text"]
    elif method == "textDocument/didChange":
        docs[msg["params"]["textDocument"]["uri"]] = msg["params"]["contentChanges"][-1]["text"]
    elif method == "textDocument/definition":
        if crash:
            sys.exit(3)
        p = msg["params"]
        pos = p["position"]
        write({"jsonrpc": "2.0", "id": mid, "result": [{
            "uri": p["textDocument"]["uri"],
            "range": {"start": {"line": pos["line"] + 1, "character": pos["character"]},
                      "end": {"line": pos["line"] + 1, "character": pos["character"]}}}]})
    elif method == "textDocument/hover":
        uri = msg["params"]["textDocument"]["uri"]
        write({"jsonrpc": "2.0", "id": mid,
               "result": {"contents": {"kind": "plaintext", "value": docs.get(uri, "")}}})
    elif method == "textDocument/completion":
        write({"jsonrpc": "2.0", "id": mid,
               "result": {"isIncomplete": False,
                          "items": [{"label": "fake_fn", "kind": 3, "detail": "int fake_fn(void)"}]}})
    elif method == "workspace/symbol":
        q = msg["params"].get("query", "")
        write({"jsonrpc": "2.0", "id": mid,
               "result": [{"name": "ws_" + q, "kind": 12,
                           "location": {"uri": "file:///p/a.c",
                                        "range": {"start": {"line": 1, "character": 0},
                                                  "end": {"line": 1, "character": 3}}}}]})
    elif method == "textDocument/prepareRename":
        pos = msg["params"]["position"]
        write({"jsonrpc": "2.0", "id": mid,
               "result": {"range": {"start": pos, "end": {"line": pos["line"], "character": pos["character"] + 3}},
                          "placeholder": "foo"}})
    elif method == "textDocument/rename":
        p = msg["params"]
        uri = p["textDocument"]["uri"]
        pos = p["position"]
        write({"jsonrpc": "2.0", "id": mid,
               "result": {"changes": {uri: [{"range": {"start": pos,
                                                       "end": {"line": pos["line"], "character": pos["character"] + 3}},
                                             "newText": p["newName"]}]}}})
    elif method == "workspace/executeCommand":
        pending_exec = mid
        write({"jsonrpc": "2.0", "id": "ae1", "method": "workspace/applyEdit",
               "params": {"edit": {"changes": {"file:///p/a.c": []}}}})
    elif mid == "ae1" and "method" not in msg:
        applied = (msg.get("result") or {}).get("applied")
        write({"jsonrpc": "2.0", "id": pending_exec, "result": "applied" if applied else "not applied"})
    elif method == "shutdown":
        write({"jsonrpc": "2.0", "id": mid, "result": None})
    elif method == "exit":
        break
    elif mid is not None and "method" not in msg:
        if mid == 0 and msg.get("result") != [{}, {}]:
            sys.exit(4)
    elif mid is not None:
        write({"jsonrpc": "2.0", "id": mid, "error": {"code": -32601, "message": "unknown"}})
