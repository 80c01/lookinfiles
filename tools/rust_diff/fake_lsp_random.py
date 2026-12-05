#!/usr/bin/env python3
"""A random language server for tools/rust_diff/diff_lsp_client.c.

usage: fake_lsp_random.py <seed> <log>

Reads Content-Length framed messages on stdin and appends each body to
<log> (the working directory first, "eof" at the end of stdin). What it
answers depends only on the seed and on the message's rank, so that two
clients sending the same messages see the same answers: initialize
answered with random capabilities and server names, with an error, or by
closing stdout; then results (null, objects quoting the paths of the
request, file URIs under /srv/p), errors, none, twice, for wrong ids,
string ids; notifications; server requests (workspace/configuration with
0 to 3 items, workspace/applyEdit, numeric and string ids); invalid JSON;
odd headers; frames written in pieces by a thread (stdin is read
meanwhile); closing stdout early (then reading stdin to its end). A
request "zz_sync" is always answered, in order, after everything before
it."""
import json
import os
import queue
import random
import re
import sys
import threading
import time

seed = int(sys.argv[1])
log = open(sys.argv[2], 'ab')
log.write(b'cwd ' + os.getcwd().encode() + b'\n')
log.flush()
out = sys.stdout.buffer
closed = False
server_id = 5000


def frame(body, rnd):
    k = rnd.randrange(10)
    if k == 0:
        head = b'Content-Type: application/vscode-jsonrpc; charset=utf-8\r\nContent-Length: %d\r\n\r\n' % len(body)
    elif k == 1:
        head = b'content-length: %d\r\n\r\n' % len(body)
    else:
        head = b'Content-Length: %d\r\n\r\n' % len(body)
    return head + body


pieces = queue.Queue()


def writer():
    while True:
        p = pieces.get()
        if p is None:
            out.flush()
            os.close(1)  # out.close() keeps fd 1 open (closefd=False)
            return
        data, pause = p
        try:
            out.write(data)
            out.flush()
        except OSError:
            pass
        if pause:
            time.sleep(0.001)


thread = threading.Thread(target=writer, daemon=True)
thread.start()


def write(obj, rnd):
    if closed:
        return
    body = obj if isinstance(obj, bytes) else json.dumps(obj, ensure_ascii=rnd.randrange(2) == 0).encode()
    data = frame(body, rnd)
    if rnd.randrange(6) == 0:
        cuts = sorted(rnd.randrange(len(data)) for _ in range(rnd.randrange(1, 4)))
        last = 0
        for c in cuts + [len(data)]:
            pieces.put((data[last:c], True))
            last = c
    else:
        pieces.put((data, False))


def close(rnd):
    global closed
    log.write(b'closing\n')  # what the client writes from now on may be lost: not compared
    log.flush()
    pieces.put(None)
    closed = True


def caps(rnd):
    c = {}
    for k in ['definitionProvider', 'hoverProvider', 'completionProvider', 'renameProvider', 'foldingRangeProvider',
              'signatureHelpProvider']:
        if rnd.randrange(2):
            c[k] = rnd.choice([True, False, None, {}, {'triggerCharacters': ['.', '(']}])
    if rnd.randrange(2):
        c['positionEncoding'] = rnd.choice(['utf-8', 'utf-16'])
    r = {'capabilities': c}
    if rnd.randrange(2):
        r['serverInfo'] = {'name': rnd.choice(['clangd', 'pyright', 'café', ''])}
    return r


def paths_of(text):
    return re.findall(r'file://[^"\\]*', text)


def result(msg, rnd, text):
    k = rnd.randrange(6)
    if k == 0:
        return None
    if k == 1:
        return [{'uri': u, 'range': {'start': {'line': 1, 'character': 2}, 'end': {'line': 1, 'character': 3}}}
                for u in paths_of(text)[:3]]
    if k == 2:
        return {'uri': 'file:///srv/p/sub/x.c', 'rootPath': '/srv/p', 'other': '/srv/px/y', 'q': '/srv/p"'}
    if k == 3:
        return 'café ☃'
    return {'n': rnd.randrange(100), 'echo': msg.get('method')}


def read_frame():
    length = None
    while True:
        line = sys.stdin.buffer.readline()
        if not line:
            return None
        if line in (b'\r\n', b'\n'):
            break
        k, _, v = line.partition(b':')
        if k.strip().lower() == b'content-length':
            length = int(v.strip())
    return sys.stdin.buffer.read(length or 0)


rank = 0
while True:
    body = read_frame()
    if body is None:
        break
    log.write(b'%d %s\n' % (len(body), body))
    log.flush()
    rank += 1
    try:
        msg = json.loads(body)
    except ValueError:
        continue
    if not isinstance(msg, dict) or 'method' not in msg or 'id' not in msg:
        continue  # notifications and replies
    rnd = random.Random(seed * 1000003 + rank)
    text = body.decode('utf-8', 'replace')
    method = msg['method']
    if method == 'zz_sync':
        write({'jsonrpc': '2.0', 'id': msg['id'], 'result': 'sync'}, rnd)
        continue
    if method == 'initialize':
        k = rnd.randrange(20)
        if k < 2:
            write({'jsonrpc': '2.0', 'id': msg['id'], 'error': {'code': -32603, 'message': 'no'}}, rnd)
        elif k == 2:
            close(rnd)
        else:
            if k == 3:
                write(b'{bad json', rnd)
            write({'jsonrpc': '2.0', 'id': msg['id'], 'result': caps(rnd)}, rnd)
        continue
    if method in ('shutdown',):
        continue
    if rnd.randrange(40) == 0:
        close(rnd)
        continue
    if rnd.randrange(5) == 0:
        write({'jsonrpc': '2.0', 'method': rnd.choice(['textDocument/publishDiagnostics', 'window/logMessage', '$/progress']),
               'params': {'uri': 'file:///srv/p/a.c', 'diagnostics': []}}, rnd)
    if rnd.randrange(6) == 0:
        server_id += 1
        sid = server_id if rnd.randrange(2) else 'req-%d' % server_id
        if rnd.randrange(2):
            write({'jsonrpc': '2.0', 'id': sid, 'method': 'workspace/configuration',
                   'params': {'items': [{'section': 's'}] * rnd.randrange(4)}}, rnd)
        else:
            write({'jsonrpc': '2.0', 'id': sid, 'method': rnd.choice(['workspace/applyEdit', 'client/registerCapability']),
                   'params': {'edit': {'changes': {}}}}, rnd)
    if rnd.randrange(12) == 0:
        write(rnd.choice([b'{', b'[1]', b'{"jsonrpc":"2.0","id":null,"result":1}', b'{"id":"7","result":1}']), rnd)
    k = rnd.randrange(10)
    if k == 0:
        pass  # never answered
    elif k == 1:
        write({'jsonrpc': '2.0', 'id': msg['id'], 'error': {'code': -32601, 'message': 'unknown'}}, rnd)
    elif k == 2:
        write({'jsonrpc': '2.0', 'id': msg['id'], 'result': result(msg, rnd, text)}, rnd)
        write({'jsonrpc': '2.0', 'id': msg['id'], 'result': 'again'}, rnd)
    elif k == 3:
        write({'jsonrpc': '2.0', 'id': msg['id'] + rnd.choice([1, 100, -100]), 'result': 1}, rnd)
    else:
        write({'jsonrpc': '2.0', 'id': msg['id'], 'result': result(msg, rnd, text)}, rnd)

log.write(b'eof\n')
log.flush()
if not closed:
    pieces.put(None)
thread.join()
