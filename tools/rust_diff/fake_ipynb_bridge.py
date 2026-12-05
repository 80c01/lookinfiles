#!/usr/bin/env python3
"""A random Jupyter bridge for tools/rust_diff/diff_ipynb_kernel.c.

usage: fake_ipynb_bridge.py <seed> <log> [--list]

Reads the command lines on stdin and appends each to <log> (FAKE_ENV
first, "eof" at the end of stdin, "exiting" before it exits on its own).
What it writes depends only on the seed and on the command's rank, so two
clients sending the same commands see the same events: status changes
(known states and others), started (members missing, not strings), errors
(with and without code, "command"), execute_input (counts that are not
numbers, out of range), outputs, clear_output, done (with and without
status), complete (matches with items that are not strings, kinds shorter
or longer, start and end out of range), input_request, lines that are not
JSON or not objects, CRLF lines; stderr text (some sessions: long, with
invalid UTF-8) and exiting with or without a last word on stderr, stdout
closed long before stderr, a line of invalid UTF-8 (sessions without
stderr: what the client keeps of it would race). Before exiting it most
often makes the kernel busy, so that the client says "exited". The command
"execute" of cell 999999 is answered done "sync" and nothing else.
With --list: the kernels event (or an error, or nothing) on stdout."""
import json
import os
import random
import sys
import time

seed = int(sys.argv[1])
log = open(sys.argv[2], 'ab')
out = sys.stdout.buffer
err = sys.stderr.buffer


def emit(obj, rnd):
    if isinstance(obj, bytes):
        line = obj
    else:
        line = json.dumps(obj, ensure_ascii=rnd.randrange(2) == 0).encode()
    out.write(line + (b'\r\n' if rnd.randrange(15) == 0 else b'\n'))
    out.flush()


def junk(rnd):
    return rnd.choice([b'', b'not json', b'[1, 2]', b'"ev"', b'{"ev": 3}', b'{"ev": "nope", "id": 1}', b'{'])


if len(sys.argv) > 3 and sys.argv[3] == '--list':
    rnd = random.Random(seed)
    log.write(b'list ' + os.environ.get('FAKE_ENV', '-').encode() + b'\n')
    log.flush()
    if rnd.randrange(3) == 0:
        err.write(rnd.choice([b'Traceback\n  boom\nNo module named jupyter_client\n', b'  \n', b'x' * 3000 + b'\nlast line\n',
                              b'caf\xe9 \xff\n']))
    for _ in range(rnd.randrange(3)):
        emit(junk(rnd), rnd)
    k = rnd.randrange(8)
    if k == 0:
        emit({'ev': 'error', 'code': rnd.choice(['no-jupyter', 'no-python']), 'message': 'missing'}, rnd)
    elif k == 1:
        emit({'ev': 'error', 'message': 'no code'}, rnd)  # does not stop the reading
    if k != 2:
        kernels = []
        for i in range(rnd.randrange(5)):
            kd = {}
            if rnd.randrange(8):
                kd['name'] = rnd.choice(['python3', 'ir', '', 'julia-1.9', 'café', 7])
            if rnd.randrange(3):
                kd['display_name'] = rnd.choice(['Python 3 (ipykernel)', 'R', '', 'with "quote"\t\x01', None])
            if rnd.randrange(3):
                kd['language'] = rnd.choice(['python', 'R', '', 3])
            kernels.append(kd if rnd.randrange(10) else 'not an object')
        emit({'ev': 'kernels', 'kernels': kernels if rnd.randrange(10) else {'a': 1}}, rnd)
        if rnd.randrange(3) == 0:
            emit({'ev': 'kernels', 'kernels': [{'name': 'second'}]}, rnd)
    sys.exit(rnd.randrange(2))

session = random.Random(seed)
utf8_session = session.randrange(8) == 0  # ends with a line of invalid UTF-8: no stderr
long_err = session.randrange(4) == 0
log.write(b'env ' + os.environ.get('FAKE_ENV', '-').encode() + b'\n')
log.flush()


def stderr_text(rnd):
    if utf8_session:
        return
    if long_err:
        err.write(b''.join(b'line %d %s\n' % (i, b'y' * rnd.randrange(80)) for i in range(rnd.randrange(10, 120))))
        if rnd.randrange(2):
            err.write(b'bad \xff\xfe utf8\n')
    else:
        err.write(rnd.choice([b'warning: x\n', b'   \n', b'Traceback (most recent call last):\n  KeyError\n', b'no newline']))
    err.flush()


def leave(rnd):
    if rnd.randrange(4):  # else the client may be off: it says nothing
        emit({'ev': 'status', 'state': 'busy'}, rnd)
    log.write(b'exiting\n')
    log.flush()
    if utf8_session:
        out.write(b'{"ev": "x\xff\xfe"}\n')
        out.flush()
        sys.exit(0)
    k = rnd.randrange(12)
    if k < 6:
        stderr_text(rnd)
    if k == 0:
        out.flush()
        os.close(1)
        time.sleep(0.7)  # past the client's wait for the rest of stderr
        err.write(b'too late\n')
    sys.exit(rnd.randrange(3))


def started(rnd):
    ev = {'ev': 'started'}
    for key, values in [('kernelspec', ['{"name": "python3"}', '']), ('language_info', ['{"name": "python"}', 3]),
                        ('display', ['Python 3', 'café']), ('python', ['~/venv/bin/python', '', None]),
                        ('env', ['proj/.venv', ''])]:
        if rnd.randrange(5):
            ev[key] = rnd.choice(values)
    return ev


def complete(rnd, cell):
    n = rnd.randrange(5)
    ev = {'ev': 'complete', 'id': cell}
    if rnd.randrange(8):
        ev['matches'] = [rnd.choice(['print', 'prop', 3, None, 'café']) for _ in range(n)]
    if rnd.randrange(3):
        ev['kinds'] = [rnd.choice(['function', 'class', '', 4]) for _ in range(rnd.randrange(6))]
    for key in ('start', 'end'):
        if rnd.randrange(6):
            ev[key] = rnd.choice([0, 3, 7, -2, 2.9, 1e12, '4'])
    return ev


def event(rnd, cell):
    k = rnd.randrange(14)
    if k == 0:
        return {'ev': 'status', 'state': rnd.choice(['starting', 'idle', 'busy', 'dead', 'other', 3])}
    if k == 1:
        return started(rnd)
    if k == 2:
        ev = {'ev': 'error', 'message': rnd.choice(['boom', 'café', 5])}
        if rnd.randrange(4):
            ev['code'] = rnd.choice(['command', 'no-kernel', 'start', 'no-jupyter-venv'])
        return ev
    if k == 3:
        return {'ev': 'execute_input', 'id': cell, 'count': rnd.choice([1, 0, -4, 2.7, '3', None, 3e10])}
    if k in (4, 5):
        ev = {'ev': 'output', 'id': rnd.choice([cell, -1, 2.5, 1e20, '7'])}
        if rnd.randrange(6):
            ev['json'] = rnd.choice(['{"output_type": "stream", "text": "hi\\n"}', '', 'café'])
        return ev
    if k == 6:
        return {'ev': 'clear_output', 'id': cell, 'wait': rnd.choice(['true', True, 'false', None])}
    if k == 7:
        ev = {'ev': 'done', 'id': cell}
        if rnd.randrange(3):
            ev['status'] = rnd.choice(['ok', 'error', 'aborted'])
        return ev
    if k == 8:
        return complete(rnd, cell)
    if k == 9:
        ev = {'ev': 'input_request', 'password': rnd.choice(['true', True, 'false'])}
        if rnd.randrange(4):
            ev['prompt'] = rnd.choice(['Name: ', '', 'café'])
        return ev
    if k == 10:
        return junk(rnd)
    return {'ev': 'status', 'state': rnd.choice(['busy', 'idle'])}


rank = 0
refused = False
while True:
    line = sys.stdin.buffer.readline()
    if not line:
        break
    log.write(line if line.endswith(b'\n') else line + b'\n')
    log.flush()
    rank += 1
    rnd = random.Random(seed * 1000003 + rank)
    try:
        cmd = json.loads(line)
    except ValueError:
        cmd = {}
    if cmd.get('op') == 'execute' and cmd.get('id') == 999999:
        emit({'ev': 'done', 'id': 999999, 'status': 'sync'}, rnd)
        continue
    cell = cmd.get('id', 0)
    if rank == 1:
        k = rnd.randrange(10)
        if k == 0:
            emit({'ev': 'error', 'code': rnd.choice(['no-python', 'no-kernel']), 'message': 'cannot'}, rnd)
            refused = True  # the client is off: exit soon, sometimes without a word
        elif k == 1:
            leave(rnd)
        else:
            emit({'ev': 'status', 'state': 'idle'}, rnd)
            emit(started(rnd), rnd)
        continue
    if rnd.randrange(30) == 0 or (refused and rnd.randrange(3) == 0):
        leave(rnd)
    if rnd.randrange(10) == 0:
        stderr_text(rnd)
    for _ in range(rnd.randrange(4)):
        emit(event(rnd, cell), rnd)
    if cmd.get('op') == 'execute' and rnd.randrange(3):
        emit({'ev': 'done', 'id': cell, 'status': 'ok'}, rnd)

log.write(b'eof\n')
log.flush()
