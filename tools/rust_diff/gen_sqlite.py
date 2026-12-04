#!/usr/bin/env python3
"""Random SQLite databases for tools/rust_diff/diff_sqlite_view.c.

usage: gen_sqlite.py <out_dir> <count> <seed>

Each database has 0 to 7 tables and views with odd names (quotes, spaces,
non-ASCII, "sqlite_" prefixes), columns of every type, rows with NULLs,
blobs, long text, newlines, invalid UTF-8 stored as text, empty tables,
WITHOUT ROWID tables, long CREATE statements, a view too slow to count; some files are then cut or
damaged, some use WAL, UTF-16 or a user version and application id. The
file names hold spaces, '?', '#' and '%' (the URI of sqlite_view)."""
import os
import random
import sqlite3
import sys

NAMES = ['t', 'users', 'my table', 'q"uote', "it's", 'δέλτα', 'x' * 70, 'Sqlite_like', 'a%b', 'order', '', 'tab\tname']
TYPES = ['INTEGER', 'TEXT', 'REAL', 'BLOB', '', 'NUMERIC', 'VARCHAR(10)']
TEXTS = ['', 'hello', 'line\nbreak', 'tab\there', 'naïve', '€' * 50, 'x' * 300, 'NULL', '"q"']


def value(rnd):
    k = rnd.randrange(8)
    if k == 0:
        return None
    if k == 1:
        return rnd.randrange(-10**12, 10**12)
    if k == 2:
        return rnd.random() * 1e6
    if k == 3:
        return bytes(rnd.randrange(256) for _ in range(rnd.randrange(0, 3000)))
    return rnd.choice(TEXTS) + str(rnd.randrange(100))


def ident(name):
    return '"' + name.replace('"', '""') + '"'


def make(path, rnd):
    con = sqlite3.connect(path)
    cur = con.cursor()
    if rnd.randrange(6) == 0:
        cur.execute('PRAGMA encoding = "UTF-16le"' if rnd.randrange(2) else 'PRAGMA encoding = "UTF-16be"')
    if rnd.randrange(5) == 0:
        cur.execute('PRAGMA user_version = %d' % rnd.randrange(1, 10**6))
    if rnd.randrange(5) == 0:
        cur.execute('PRAGMA application_id = %d' % rnd.randrange(1, 2**31))
    if rnd.randrange(5) == 0:
        cur.execute('PRAGMA journal_mode = WAL')
    tables = []
    for i in range(rnd.randrange(0, 8)):
        name = rnd.choice(NAMES) + ('' if rnd.randrange(3) else str(i))
        if name in tables:
            continue
        cols = ['c%d %s' % (k, rnd.choice(TYPES)) for k in range(rnd.randrange(1, 9))]
        if rnd.randrange(4) == 0:
            cols.append('"odd ""col"" %d" TEXT' % i)
        if rnd.randrange(5) == 0:
            cols.append('long_%s TEXT DEFAULT \'%s\'' % (i, 'x' * rnd.randrange(100, 250)))
        without = rnd.randrange(6) == 0
        if without:
            cols.append('PRIMARY KEY (c0)')
        sep = rnd.choice([', ', ',\n  ', ',\t', ',\r\n'])
        try:
            cur.execute('CREATE TABLE %s (%s)%s' % (ident(name), sep.join(cols), ' WITHOUT ROWID' if without else ''))
        except sqlite3.Error:
            continue
        tables.append(name)
        n_cols = len([c for c in cols if not c.startswith('PRIMARY')])
        for r in range(rnd.choice([0, 1, 3, 49, 50, 51, 120])):
            row = [value(rnd) for _ in range(n_cols)]
            if without:
                row[0] = r
            try:
                cur.execute('INSERT INTO %s VALUES (%s)' % (ident(name), ', '.join('?' * n_cols)), row)
            except sqlite3.Error:
                pass
        if rnd.randrange(5) == 0:
            # Invalid UTF-8 stored as text
            try:
                cur.execute('INSERT INTO %s (c0) VALUES (CAST(X\'41FF80C3\' AS TEXT))' % ident(name))
            except sqlite3.Error:
                pass
    for i in range(rnd.randrange(0, 3)):
        if tables:
            try:
                cur.execute('CREATE VIEW %s AS SELECT * FROM %s' % (ident('v%d %s' % (i, rnd.choice(NAMES))), ident(rnd.choice(tables))))
            except sqlite3.Error:
                pass
    if rnd.randrange(8) == 0:
        # Counting it takes far longer than the query budget: "many"
        cur.execute('CREATE VIEW endless AS WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c '
                    'LIMIT 1000000000) SELECT x FROM c')
    con.commit()
    con.close()


def damage(path, rnd):
    with open(path, 'rb') as f:
        data = bytearray(f.read())
    k = rnd.randrange(4)
    if k == 0:
        data = data[:rnd.randrange(0, len(data) + 1)]
    elif k == 1:
        for _ in range(rnd.randrange(1, 20)):
            if data:
                data[rnd.randrange(len(data))] = rnd.randrange(256)
    elif k == 2 and len(data) > 100:
        for i in range(100, len(data)):
            data[i] = rnd.randrange(256)
    else:
        data[16:100] = bytes(rnd.randrange(256) for _ in range(84))
    with open(path, 'wb') as f:
        f.write(data)


def main():
    out, count, seed = sys.argv[1], int(sys.argv[2]), int(sys.argv[3])
    rnd = random.Random(seed)
    os.makedirs(out, exist_ok=True)
    marks = ['', ' ', '?', '#', '%20', 'é']
    for i in range(count):
        path = os.path.join(out, 'db%d%s.sqlite' % (i, rnd.choice(marks)))
        make(path, rnd)
        for extra in ('-wal', '-shm'):
            if os.path.exists(path + extra):
                os.remove(path + extra)
        if rnd.randrange(6) == 0:
            damage(path, rnd)


main()
