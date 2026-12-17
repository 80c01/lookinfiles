#!/usr/bin/env python3
"""A random debug adapter for tools/rust_diff/diff_dap_client.c.

usage: fake_dap_random.py <seed> <log>

Reads Content-Length framed messages on stdin and appends each body to
<log> (with the working directory first). What it answers depends only on
the seed and on the message's rank, so that two clients sending the same
messages see the same answers: responses ok or failed, none, twice, for a
wrong request_seq, with bodies of 0 to 200 kB; events before or after;
reverse requests (runInTerminal); invalid JSON, non-objects, messages
without a type; odd headers; frames written in small pieces (by a thread, stdin being read meanwhile); text on
standard error (invalid UTF-8 too); closing stdout early (then reading
stdin to its end). A request named "zz_sync" is always answered, in
order, after everything before it, and first marked on standard error."""
import json
import os
import queue
import random
import sys
import threading
import time

seed = int(sys.argv[1])
log = open(sys.argv[2], 'ab')
log.write(b'cwd ' + os.getcwd().encode() + b'\n')
log.flush()
out = sys.stdout.buffer
err = sys.stderr.buffer
seq = 1000
closed = False


def frame(body, rnd):
    k = rnd.randrange(12)
    if k == 0:
        head = b'Content-Type: application/vscode-jsonrpc; charset=utf-8\r\nContent-Length: %d\r\n\r\n' % len(body)
    elif k == 1:
        head = b'content-length: %d\r\n\r\n' % len(body)
    elif k == 2:
        head = b'Content-Length:%d\r\n\r\n' % len(body)
    else:
        head = b'Content-Length: %d\r\n\r\n' % len(body)
    return head + body


# stdout is written by a thread, so that stdin is read meanwhile: a client
# writing a big request at once waits for us while we would wait for it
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


def write(body, rnd):
    if closed:
        return
    data = frame(body, rnd)
    if rnd.randrange(6) == 0:
        cuts = sorted(rnd.randrange(len(data)) for _ in range(rnd.randrange(1, 5)))
        last = 0
        for c in cuts + [len(data)]:
            pieces.put((data[last:c], True))
            last = c
    else:
        pieces.put((data, False))


def message(obj):
    return json.dumps(obj, ensure_ascii=rnd_ascii).encode()


rnd_ascii = True


def body_value(rnd):
    k = rnd.randrange(8)
    if k == 0:
        return None
    if k == 1:
        return {'big': 'x' * rnd.choice([100, 70000, 200000])}
    if k == 2:
        return {'threads': [{'id': i, 'name': 'thréad %d' % i} for i in range(rnd.randrange(4))]}
    if k == 3:
        return []
    return {'value': rnd.choice(['42', '', 'café', '"quoted"', '☃']), 'n': rnd.randrange(100)}


def event(rnd):
    global seq
    seq += 1
    ev = {'seq': seq, 'type': 'event', 'event': rnd.choice(['stopped', 'output', 'initialized', 'terminated', 'exited', 'thé'])}
    if rnd.randrange(3):
        ev['body'] = body_value(rnd) if rnd.randrange(2) else {'category': 'stdout', 'output': 'out\n'}
    return message(ev)


def respond(msg, rnd, request_seq=None, success=None):
    global seq
    seq += 1
    ok = rnd.randrange(3) != 0 if success is None else success
    r = {'seq': seq, 'type': 'response', 'request_seq': msg.get('seq') if request_seq is None else request_seq,
         'success': ok, 'command': msg.get('command')}
    if not ok and rnd.randrange(3):
        r['message'] = rnd.choice(['failed', 'not é ok', ''])
    b = body_value(rnd)
    if b is not None:
        r['body'] = b
    return message(r)


def junk(rnd):
    return rnd.choice([b'{', b'[1,2]', b'"str"', b'{"seq": 3}', b'{"type": "weird", "seq": 1}', b'',
                       b'{"type": "response", "request_seq": "x"}', b'\xff\xfe', b'null'])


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


start = random.Random(seed * 7919)
if start.randrange(3) == 0:
    write(event(start), start)
if start.randrange(3) == 0:
    err.write(start.choice([b'gdb starting\n', b'bad \xff byte\n', 'café\n'.encode()]))
    err.flush()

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
    if msg.get('type') != 'request':
        continue
    rnd = random.Random(seed * 1000003 + rank)
    rnd_ascii = rnd.randrange(2) == 0
    if msg.get('command') == 'zz_sync':
        err.write(b'@@sync %d\n' % msg.get('seq', 0))  # stderr read up to here before the client is freed
        err.flush()
        write(respond(msg, rnd, success=True), rnd)
        continue
    if rnd.randrange(40) == 0:
        log.write(b'closing\n')  # what the client writes from now on may be lost: not compared
        log.flush()
        pieces.put(None)
        closed = True
        continue
    if rnd.randrange(4) == 0:
        write(event(rnd), rnd)
    if rnd.randrange(8) == 0:
        err.write(rnd.choice([b'warning: x\n', b'\xc3\x28 bad\n', b'line one\nline two\n', b'\xe2\x98\x83\n']))
        err.flush()
    if rnd.randrange(10) == 0:
        seq += 1
        write(message({'seq': seq, 'type': 'request', 'command': rnd.choice(['runInTerminal', 'startDebugging']),
                       'arguments': {'args': ['sh']}}), rnd)
    if rnd.randrange(10) == 0:
        write(junk(rnd), rnd)
    k = rnd.randrange(10)
    if k == 0:
        pass  # never answered
    elif k == 1:
        write(respond(msg, rnd), rnd)
        write(respond(msg, rnd), rnd)  # twice: the second is dropped
    elif k == 2:
        write(respond(msg, rnd, request_seq=rnd.choice([0, -1, 99999, msg.get('seq', 0) + 1])), rnd)
    else:
        write(respond(msg, rnd), rnd)
    if rnd.randrange(5) == 0:
        write(event(rnd), rnd)
if not closed:
    pieces.put(None)
thread.join()
