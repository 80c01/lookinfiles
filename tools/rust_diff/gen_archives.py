#!/usr/bin/env python3
"""Random archives for tools/rust_diff/diff_archive_extract.c.

usage: gen_archives.py <out_dir> <count> <seed>

Writes <count> archives: ZIP (stored and deflated, empty, with a prefix so
that libarchive reads it, not zip_reader), tar plain, gzip, bzip2 and xz,
some with uncompressed sizes smaller than their data, some written as a stream (data descriptors: libarchive learns the sizes
after the data), under names with and without their usual suffix. Entries: files of 0 bytes
to 300 kB, directories, symbolic and hard links, FIFOs, names with spaces,
"./", "..", backslashes, colons, non-ASCII and invalid UTF-8, duplicates;
a sixth are cut or damaged afterwards, and some files are not archives at
all. Next to each archive, <archive>.names lists (one per line, as bytes)
the names the test asks for: every entry and some that are not there."""
import io
import os
import random
import sys
import tarfile
import zipfile

NAMES = ['a.txt', 'dir/b.bin', 'dir/sub/c', 'space name.txt', 'naïve/é.txt', './dot/d', 'x/../y', 'back\\slash',
         'c:colon', 'deep/' * 12 + 'z', 'big.dat', 'empty', 'dup']


def data(rnd):
    n = rnd.choice([0, 1, 10, 4096, 65535, 65536, 65537, 200000, 300000])
    return bytes(rnd.randrange(256) for _ in range(min(n, 64))) * (n // 64) + bytes(n % 64)


def entry_names(rnd):
    names = rnd.sample(NAMES, rnd.randrange(1, len(NAMES)))
    if rnd.randrange(4) == 0:
        names.append('dup')
    return names


class Stream(io.RawIOBase):
    """A file that cannot seek: zipfile then writes data descriptors (sizes
    after the data), which libarchive's streaming reader does not know first"""

    def __init__(self):
        self.data = bytearray()

    def writable(self):
        return True

    def write(self, b):
        self.data += b
        return len(b)


def lie(z, rnd):
    """The uncompressed sizes of the local and central headers made small:
    the data is longer than announced"""
    z = bytearray(z)
    for sig, at in ((b'PK\x03\x04', 22), (b'PK\x01\x02', 24)):
        p = z.find(sig)
        while p >= 0:
            if p + at + 4 <= len(z):
                z[p + at:p + at + 4] = rnd.randrange(0, 12).to_bytes(4, 'little')
            p = z.find(sig, p + 4)
    return bytes(z)


def make_zip(path, rnd, prefix):
    streamed = prefix and rnd.randrange(2) == 0
    buf = Stream() if streamed else io.BytesIO()
    names = []
    with zipfile.ZipFile(buf, 'w', rnd.choice([zipfile.ZIP_STORED, zipfile.ZIP_DEFLATED])) as z:
        for name in entry_names(rnd):
            if rnd.randrange(8) == 0:
                z.writestr(name.rstrip('/') + '/', b'')
                names.append(name.rstrip('/') + '/')
            else:
                z.writestr(name, data(rnd))
                names.append(name)
    out = bytes(buf.data) if streamed else buf.getvalue()
    if rnd.randrange(4) == 0:
        out = lie(out, rnd)
    with open(path, 'wb') as f:
        if prefix:
            f.write(b'#!/bin/sh\nexit 0\n' + bytes(rnd.randrange(256) for _ in range(rnd.randrange(0, 100))))
        f.write(out)
    return [n.encode() for n in names]


def make_tar(path, rnd, mode):
    names = []
    fmt = rnd.choice([tarfile.GNU_FORMAT, tarfile.PAX_FORMAT, tarfile.USTAR_FORMAT])
    with tarfile.open(path, mode, format=fmt, encoding='utf-8', errors='surrogateescape') as t:
        for name in entry_names(rnd):
            if rnd.randrange(10) == 0:
                name = name + '\udcff'  # invalid UTF-8 byte
            info = tarfile.TarInfo(name)
            kind = rnd.randrange(12)
            payload = b''
            if kind == 0:
                info.type = tarfile.DIRTYPE
            elif kind == 1:
                info.type, info.linkname = tarfile.SYMTYPE, 'a.txt'
            elif kind == 2:
                info.type, info.linkname = tarfile.LNKTYPE, names[0].decode('utf-8', 'surrogateescape') if names else 'a.txt'
            elif kind == 3:
                info.type = tarfile.FIFOTYPE
            else:
                payload = data(rnd)
                info.size = len(payload)
            try:
                t.addfile(info, io.BytesIO(payload) if payload else None)
            except (ValueError, tarfile.TarError):
                continue
            names.append(name.encode('utf-8', 'surrogateescape'))
    return names


def damage(path, rnd):
    with open(path, 'rb') as f:
        b = bytearray(f.read())
    if rnd.randrange(2) and b:
        b = b[:rnd.randrange(len(b))]
    else:
        for _ in range(rnd.randrange(1, 30)):
            if len(b) > 4:
                b[rnd.randrange(4, len(b))] = rnd.randrange(256)
    with open(path, 'wb') as f:
        f.write(b)


def main():
    out, count, seed = sys.argv[1], int(sys.argv[2]), int(sys.argv[3])
    rnd = random.Random(seed)
    os.makedirs(out, exist_ok=True)
    kinds = [('.zip', None), ('.jar', None), ('.sfx', 'zip-prefix'), ('.tar', 'w'), ('.tar.gz', 'w:gz'),
             ('.tgz', 'w:gz'), ('.tar.bz2', 'w:bz2'), ('.tar.xz', 'w:xz'), ('.bin', 'w:gz'), ('.txt', 'text')]
    for i in range(count):
        ext, mode = rnd.choice(kinds)
        path = os.path.join(out, 'a%d%s' % (i, ext))
        if mode is None or mode == 'zip-prefix':
            names = make_zip(path, rnd, mode == 'zip-prefix')
        elif mode == 'text':
            with open(path, 'wb') as f:
                f.write(rnd.choice([b'', b'P', b'PK', b'PK\x03', b'PK\x05\x06' + bytes(18), b'hello world\n' * 50]))
            names = [b'a.txt']
        else:
            names = make_tar(path, rnd, mode)
        if rnd.randrange(6) == 0:
            damage(path, rnd)
        names += [b'missing', b'', b'a.txt/', b'A.TXT', b'dir', b'dir/']
        with open(path + '.names', 'wb') as f:
            f.write(b'\n'.join(names) + b'\n')


main()
