#!/usr/bin/env python3
"""A random language server for tools/rust_diff/diff_code_intel.c.

usage: fake_lsp_intel.py <dir> <name>

Reads Content-Length framed messages on stdin. <dir>/seed holds the round's
seed, <dir>/caps-<name>.json the capabilities to answer initialize with
({"fail": "error"} or {"fail": "exit"}: initialize refused, or stdout
closed). Each message received is appended to <dir>/log-<name>-<folder of
the working directory> as JSON with sorted keys (the version of the
documents left out: a document synchronized by a timer or by the next
request differs only there). What it answers depends only on the seed and
on the rank of the request in this process, so that both sides of the test
see the same answers: errors, null, and results of each method (locations
and links in the open documents, files of the project and missing files,
positions in and out of the lines, hover, signatures, symbols as trees or
lists, completions with edits, prepareRename's forms, workspace edits,
text edits, code actions and commands), each request preceded at random by
publishDiagnostics (an open document, a file not open, without uri) and by
a server request (workspace/configuration); workspace/executeCommand by a
workspace/applyEdit on the open documents. "zz/barrier" is answered with
null, after everything before it."""
import json
import os
import random
import sys

base = sys.argv[1]
name = sys.argv[2]
seed = open(os.path.join(base, 'seed')).read().strip()
log = open(os.path.join(base, 'log-%s-%s' % (name, os.path.basename(os.getcwd()))), 'a')
out = sys.stdout.buffer
inp = sys.stdin.buffer
docs = {}  # uri -> text
root = None
rank = 0
server_id = 900
utf8 = False  # the server counts bytes


def send(obj):
    obj['jsonrpc'] = '2.0'
    body = json.dumps(obj).encode()
    out.write(b'Content-Length: %d\r\n\r\n' % len(body) + body)
    out.flush()


def read():
    length = None
    while True:
        line = inp.readline()
        if not line:
            return None
        line = line.strip()
        if not line:
            break
        k, _, v = line.partition(b':')
        if k.strip().lower() == b'content-length':
            length = int(v)
    if length is None:
        return None
    return json.loads(inp.read(length))


def uri_choices(rnd):
    out = list(docs.keys())
    if root:
        out += [root + '/main.c', root + '/util.c', root + '/sub/lib.c', root + '/gone.c', root + '/script.py']
    return out or ['file:///nowhere.c']


def doc_text(uri):
    """The text of a document: as sent, else the file's"""
    if uri in docs:
        return docs[uri]
    try:
        with open(uri[len('file://'):] if uri.startswith('file://') else uri, encoding='utf-8') as f:
            return f.read()
    except (OSError, ValueError):
        return ''


def pos(rnd, uri):
    if utf8 and uri not in docs:
        # a file another server or nobody follows: its buffer may not be the
        # file; the line's start or past its end (in a character: see below)
        return {'line': rnd.randrange(len(doc_text(uri).split('\n')) + 2), 'character': rnd.choice([0, 0, 500])}
    lines = doc_text(uri).split('\n')
    if rnd.randrange(8) == 0:
        line, col = rnd.randrange(len(lines) + 3), rnd.randrange(60)
        if utf8 and line < len(lines):
            b = lines[line].encode('utf-8')
            while 0 < col < len(b) and (b[col] & 0xC0) == 0x80:
                col -= 1
        return {'line': line, 'character': col}
    line = rnd.randrange(len(lines))
    text = lines[line]
    if utf8:
        # on a character's start or past the end (a byte inside a character
        # is a server's bug the client does not survive: code_diag's tags)
        k = rnd.randrange(len(text) + 3)
        return {'line': line, 'character': len(text[:k].encode('utf-8')) + max(0, k - len(text))}
    return {'line': line, 'character': rnd.randrange(len(text.encode('utf-16-le')) // 2 + 3)}


def rng(rnd, uri):
    a = pos(rnd, uri)
    if rnd.randrange(3) == 0:
        return {'start': a, 'end': dict(a)}
    b = pos(rnd, uri)
    if (b['line'], b['character']) < (a['line'], a['character']) and rnd.randrange(4):
        a, b = b, a
    return {'start': a, 'end': b}


def word(rnd):
    return rnd.choice(['main', 'f', 'été', 'value', 'x_1', 'Ω', '', 'a b', 'tab\tx', 'quote"s'])


def location(rnd):
    uri = rnd.choice(uri_choices(rnd))
    if rnd.randrange(4) == 0:
        return {'targetUri': uri, 'targetRange': rng(rnd, uri), 'targetSelectionRange': rng(rnd, uri)}
    return {'uri': uri, 'range': rng(rnd, uri)}


def text_edits(rnd, uri):
    return [{'range': rng(rnd, uri), 'newText': rnd.choice(['', 'x', 'é\n', '  ', word(rnd)])}
            for _ in range(rnd.randrange(4))]


def safe_pos(rnd, uri):
    """A position on a character of the document (in the server's units):
    applied to a buffer, a column inside a character is an assertion of GTK
    (code_edits, both sides)"""
    lines = docs.get(uri, '').split('\n')
    line = rnd.randrange(len(lines))
    text = lines[line][:rnd.randrange(len(lines[line]) + 1)]
    if utf8:
        return {'line': line, 'character': len(text.encode('utf-8'))}
    return {'line': line, 'character': len(text.encode('utf-16-le')) // 2}


def safe_edits(rnd, uri):
    out = []
    for _ in range(rnd.randrange(4)):
        a = safe_pos(rnd, uri)
        b = safe_pos(rnd, uri) if rnd.randrange(3) else dict(a)
        if (b['line'], b['character']) < (a['line'], a['character']):
            a, b = b, a
        out.append({'range': {'start': a, 'end': b}, 'newText': rnd.choice(['', 'x', 'é\n', '  ', word(rnd)])})
    return out


def workspace_edit(rnd, apply=False):
    uris = [u for u in docs] or uri_choices(rnd)
    edits = safe_edits if apply else text_edits
    if rnd.randrange(2):
        return {'changes': {u: edits(rnd, u) for u in rnd.sample(uris, min(len(uris), rnd.randrange(1, 3)))}}
    return {'documentChanges': [{'textDocument': {'uri': u, 'version': None}, 'edits': edits(rnd, u)}
                                for u in rnd.sample(uris, min(len(uris), rnd.randrange(1, 3)))]}


def symbol(rnd, uri, depth, info):
    s = {'name': word(rnd), 'kind': rnd.randrange(0, 28)}
    if rnd.randrange(2):
        s['detail'] = word(rnd)
    if info:
        s['location'] = {'uri': rnd.choice(uri_choices(rnd)) if rnd.randrange(2) else uri, 'range': rng(rnd, uri)}
        if rnd.randrange(2):
            s['containerName'] = word(rnd)
    else:
        s['range'] = rng(rnd, uri)
        s['selectionRange'] = rng(rnd, uri)
        if depth < 2 and rnd.randrange(3) == 0:
            s['children'] = [symbol(rnd, uri, depth + 1, False) for _ in range(rnd.randrange(3))]
    return s


def completion_item(rnd, uri):
    it = {'label': word(rnd) or 'l'}
    for k in ('detail', 'insertText', 'filterText', 'sortText'):
        if rnd.randrange(2):
            it[k] = word(rnd)
    if rnd.randrange(2):
        it['kind'] = rnd.randrange(1, 26)
    if rnd.randrange(3) == 0:
        it['documentation'] = rnd.choice([word(rnd), {'kind': 'markdown', 'value': '*' + word(rnd) + '*'}])
    k = rnd.randrange(4)
    if k == 1:
        it['textEdit'] = {'range': rng(rnd, uri), 'newText': word(rnd)}
    elif k == 2:
        it['textEdit'] = {'insert': rng(rnd, uri), 'replace': rng(rnd, uri), 'newText': word(rnd)}
    return it


def action(rnd, uri):
    if rnd.randrange(4) == 0:
        return {'title': word(rnd), 'command': 'cmd.' + word(rnd), 'arguments': [1, word(rnd)]}
    a = {'title': word(rnd) or 'Fix'}
    if rnd.randrange(2):
        a['kind'] = rnd.choice(['quickfix', 'refactor.extract', 'source.organizeImports', ''])
    if rnd.randrange(3) == 0:
        a['isPreferred'] = True
    if rnd.randrange(4) == 0:
        a['disabled'] = {'reason': word(rnd)}
    if rnd.randrange(2):
        a['edit'] = workspace_edit(rnd)
    if rnd.randrange(3) == 0:
        a['command'] = {'title': 't', 'command': 'cmd.run', 'arguments': [word(rnd)]}
    if rnd.randrange(2):
        a['data'] = {'n': rnd.randrange(9)}
    return a


def result_of(method, params, rnd):
    uri = (params.get('textDocument') or {}).get('uri') if isinstance(params, dict) else None
    uri = uri or rnd.choice(uri_choices(rnd))
    if method in ('textDocument/definition', 'textDocument/declaration', 'textDocument/references'):
        k = rnd.randrange(4)
        if k == 0:
            return location(rnd)
        return [location(rnd) for _ in range(rnd.randrange(5))]
    if method == 'textDocument/hover':
        return rnd.choice([
            {'contents': {'kind': 'markdown', 'value': '**' + word(rnd) + '**\n\ntext'}},
            {'contents': word(rnd)},
            {'contents': [{'language': 'c', 'value': 'int f(void)'}, word(rnd)]},
            {'contents': ''},
        ])
    if method == 'textDocument/signatureHelp':
        label = 'f(int a, char *b)'
        sig = {'label': label, 'parameters': [{'label': 'int a'}, {'label': [9, 16]}]}
        if rnd.randrange(2):
            sig['documentation'] = word(rnd)
        return {'signatures': [sig] * rnd.randrange(3), 'activeSignature': rnd.randrange(3),
                'activeParameter': rnd.randrange(4)}
    if method == 'textDocument/documentSymbol':
        info = rnd.randrange(3) == 0
        return [symbol(rnd, uri, 0, info) for _ in range(rnd.randrange(5))]
    if method == 'workspace/symbol':
        return [symbol(rnd, rnd.choice(uri_choices(rnd)), 0, True) for _ in range(rnd.randrange(5))]
    if method == 'textDocument/completion':
        items = [completion_item(rnd, uri) for _ in range(rnd.randrange(5))]
        return items if rnd.randrange(2) else {'isIncomplete': rnd.randrange(2) == 1, 'items': items}
    if method == 'textDocument/prepareRename':
        return rnd.choice([rng(rnd, uri), {'range': rng(rnd, uri), 'placeholder': word(rnd)},
                           {'defaultBehavior': True}, {'bad': 1}])
    if method == 'textDocument/rename':
        return workspace_edit(rnd)
    if method in ('textDocument/formatting', 'textDocument/rangeFormatting'):
        return text_edits(rnd, uri)
    if method == 'textDocument/codeAction':
        return [action(rnd, uri) for _ in range(rnd.randrange(5))]
    if method == 'codeAction/resolve':
        a = action(rnd, uri)
        a['edit'] = workspace_edit(rnd)
        return a
    if method == 'workspace/executeCommand':
        return None
    return rnd.choice([[], {'k': [1, 2]}, [{'startLine': rnd.randrange(9), 'endLine': rnd.randrange(9)}], 'text', 3])


def diagnostics(rnd):
    k = rnd.randrange(5)
    uri = rnd.choice(uri_choices(rnd))
    if k == 0:
        return {'diagnostics': []}
    items = []
    for _ in range(rnd.randrange(4)):
        d = {'range': rng(rnd, uri), 'message': word(rnd) or 'm'}
        if rnd.randrange(4):
            d['severity'] = rnd.randrange(1, 5)
        if rnd.randrange(2):
            d['source'] = rnd.choice(['cc', 'lint'])
        items.append(d)
    return {'uri': uri, 'diagnostics': items}


def logged(msg):
    m = json.loads(json.dumps(msg))
    td = (m.get('params') or {}).get('textDocument') if isinstance(m.get('params'), dict) else None
    if isinstance(td, dict):
        td.pop('version', None)
    if m.get('method') == 'initialize':
        m['params'].pop('processId', None)  # each side's own
    log.write(json.dumps(m, sort_keys=True, ensure_ascii=False) + '\n')
    log.flush()


def main():
    global root, rank, server_id, utf8
    while True:
        msg = read()
        if msg is None:
            return
        logged(msg)
        method = msg.get('method')
        params = msg.get('params')
        if 'id' in msg and method is None:
            continue  # a response to a server request
        if method == 'initialize':
            caps = json.load(open(os.path.join(base, 'caps-%s.json' % name)))
            fail = caps.pop('fail', None)
            if fail == 'exit':
                return
            if fail == 'error':
                send({'id': msg['id'], 'error': {'code': -32603, 'message': 'no'}})
                continue
            root = (params or {}).get('rootUri')
            utf8 = caps.get('positionEncoding') == 'utf-8'
            info = caps.pop('serverInfo', None)
            result = {'capabilities': caps}
            if info:
                result['serverInfo'] = {'name': info}
            send({'id': msg['id'], 'result': result})
            continue
        if method == 'textDocument/didOpen':
            docs[params['textDocument']['uri']] = params['textDocument'].get('text', '')
            continue
        if method == 'textDocument/didChange':
            ch = params.get('contentChanges') or [{}]
            docs[params['textDocument']['uri']] = ch[-1].get('text', '')
            continue
        if method == 'textDocument/didClose':
            docs.pop(params['textDocument']['uri'], None)
            continue
        if method == 'shutdown':
            send({'id': msg['id'], 'result': None})
            continue
        if method == 'exit':
            return
        if 'id' not in msg:
            continue
        if method == 'zz/barrier':
            send({'id': msg['id'], 'result': None})
            continue
        rank += 1
        rnd = random.Random('%s-%d' % (seed, rank))
        if rnd.randrange(3) == 0:
            send({'method': 'textDocument/publishDiagnostics', 'params': diagnostics(rnd)})
        if rnd.randrange(8) == 0:
            server_id += 1
            send({'id': server_id, 'method': 'workspace/configuration', 'params': {'items': [{'section': 'x'}]}})
        if method == 'workspace/executeCommand' and rnd.randrange(4):
            server_id += 1
            send({'id': server_id, 'method': 'workspace/applyEdit',
                  'params': {'label': 'cmd', 'edit': workspace_edit(rnd, True)} if rnd.randrange(5) else {'x': 1}})
        k = rnd.randrange(10)
        if k == 0:
            send({'id': msg['id'], 'error': {'code': -32603, 'message': 'failed'}})
        elif k == 1:
            send({'id': msg['id'], 'result': None})
        else:
            send({'id': msg['id'], 'result': result_of(method, params, rnd)})


main()
