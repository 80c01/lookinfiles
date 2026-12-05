#!/usr/bin/env python3
"""Random archives for tools/rust_diff/diff_archive_listing.c, besides
those of gen_archives.py: what archive_listing reads by itself.

usage: gen_listing.py <out_dir> <count> <seed>

ar archives (GNU with a long name table "//", BSD "#1/<n>" names, symbol
tables "/", "/SYM64/", "__.SYMDEF", odd sizes, signed and huge numbers),
tar archives built header by header (ustar with prefixes, old V7 headers,
GNU long names and links "L" / "K", pax records "x" and "g" with odd
lengths, base-256 numbers, every type flag, bad checksums, missing end
blocks, single zero blocks between entries, octal numbers led by NULs or
blanks, long names and pax headers of several kB), gzip files of one file (FNAME, FEXTRA, FCOMMENT, empty, a tar
inside), bzip2, xz and LZMA files of one file, JAR files with manifests
(continuation lines, CR LF, empty, invalid UTF-8)."""
import bz2
import gzip
import io
import lzma
import os
import random
import struct
import sys
import zipfile


def rbytes(rnd, n):
    return bytes(rnd.randrange(256) for _ in range(n))


def name(rnd):
    return rnd.choice([b'a.txt', b'dir/', b'dir/b', b'x' * 99, b'y' * 100, b'z' * 150, b'na\xc3\xafve',
                       b'bad\xff\xfe', b'', b'./c', b'sp ace', b'd/e/f/g.h'])


# --- ar ---

def ar_member(rnd, nm, data, mtime=None, size=None):
    mt = str(mtime if mtime is not None else rnd.randrange(0, 2**31)).encode()
    sz = str(len(data) if size is None else size).encode()
    head = nm.ljust(16)[:16] + mt.ljust(12)[:12] + b'0     0     100644  ' + sz.ljust(10)[:10] + b'`\n'
    assert len(head) == 60, len(head)
    return head + data + (b'\n' if len(data) % 2 else b'')


def make_ar(rnd):
    out = b'!<arch>\n'
    table = b''
    long_names = []
    if rnd.randrange(2):
        for _ in range(rnd.randrange(1, 4)):
            nm = name(rnd).replace(b'/', b'_') + b'_long_member_name.o'
            long_names.append(len(table))
            table += nm + rnd.choice([b'/\n', b'\n', b'/', b''])
    for _ in range(rnd.randrange(0, 2)):
        out += ar_member(rnd, rnd.choice([b'/', b'/SYM64/', b'__.SYMDEF']), rbytes(rnd, rnd.randrange(0, 40)))
    if long_names:
        out += ar_member(rnd, b'//', table)
    for i in range(rnd.randrange(0, 8)):
        k = rnd.randrange(8)
        data = rbytes(rnd, rnd.choice([0, 1, 7, 100, 5000]))
        if k == 0 and long_names:
            out += ar_member(rnd, b'/' + str(rnd.choice(long_names + [9999])).encode(), data)
        elif k == 1:
            nm = name(rnd) + b'.bsd'
            n = len(nm) + rnd.choice([0, 0, 3])
            out += ar_member(rnd, b'#1/' + str(n).encode(), nm.ljust(n, b'\0') + data, size=n + len(data))
        elif k == 2:
            out += ar_member(rnd, b'#1/' + rnd.choice([b'99999999999', b'4000000', b'-5', b'x']), data)
        elif k == 3:
            out += ar_member(rnd, b'f%d.o' % i, data, mtime=rnd.choice([-1, 99999999999, 0]))
        elif k == 4:
            out += ar_member(rnd, b'g%d.o' % i, data, size=rnd.choice([b'-3', b'', b' 12', b'99999999999']).decode() or '0')
        else:
            out += ar_member(rnd, (b'm%d.o/' % i) if rnd.randrange(2) else (b'm%d.o' % i), data)
    return out


# --- tar ---

def octal(v, n):
    return (b'%0*o' % (n - 1, v))[-(n - 1):] + b'\0'


def tar_header(rnd, nm, size, flag, link=b'', prefix=b'', ustar=True, b256=False, mtime=None):
    h = bytearray(512)
    h[0:100] = nm[:100].ljust(100, b'\0')
    h[100:108] = octal(0o644, 8)
    h[108:116] = octal(0, 8)
    h[116:124] = octal(0, 8)
    if b256:
        h[124:136] = b'\x80' + size.to_bytes(11, 'big')
    else:
        h[124:136] = octal(size, 12)
        if rnd.randrange(5) == 0:  # leading NULs or blanks instead of zeros
            digits = b'%o' % size
            h[124:136] = (rnd.choice([b'\0', b' ']) * (11 - len(digits)) + digits + b'\0')[-12:]
    mt = rnd.randrange(0, 2**33) if mtime is None else mtime
    h[136:148] = (b'\x80' + mt.to_bytes(11, 'big')) if rnd.randrange(8) == 0 else octal(mt % 8**11, 12)
    h[156:157] = flag
    h[157:257] = link[:100].ljust(100, b'\0')
    if ustar:
        h[257:263] = rnd.choice([b'ustar\0', b'ustar '])
        h[263:265] = b'00'
        h[345:500] = prefix[:155].ljust(155, b'\0')
    h[148:156] = b' ' * 8
    s = sum(h)
    h[148:156] = rnd.choice([b'%06o\0 ' % s, b'%07o\0' % s, b' %06o ' % s, b'%06o\0 ' % (s + 1), b'        ', b'-%05o\0 ' % s])
    if rnd.randrange(12) == 0:
        h[148:156] = b'\v%06o' % s + b'\0'
    return bytes(h)


def pad(data):
    return data + b'\0' * (-len(data) % 512)


def pax_record(rnd, key, value):
    body = b' ' + key + b'=' + value + b'\n'
    n = len(body) + 2
    n = n + len(str(n)) - 2
    if len(str(n).encode() + body) != n:
        n += 1
    rec = str(n).encode() + body
    k = rnd.randrange(10)
    if k == 0:
        return b'1' + body  # shorter than its own digits
    if k == 1:
        return b'-1' + body
    if k == 2:
        return b'0' + body
    if k == 3:
        return b'99999' + body
    return rec


def make_tar(rnd):
    out = b''
    for _ in range(rnd.randrange(0, 9)):
        k = rnd.randrange(10)
        data = rbytes(rnd, rnd.choice([0, 1, 511, 512, 513, 3000]))
        ustar = rnd.randrange(4) != 0
        if k == 0:
            long = name(rnd) * rnd.randrange(1, 4) * rnd.choice([1, 1, 30]) + b'/long'
            out += tar_header(rnd, b'././@LongLink', len(long) + 1, b'L', ustar=ustar) + pad(long + b'\0')
        elif k == 1:
            long = b'target/' * rnd.randrange(1, 30)
            out += tar_header(rnd, b'././@LongLink', len(long), b'K', ustar=ustar) + pad(long)
        elif k == 2:
            recs = b''.join(pax_record(rnd, rnd.choice([b'path', b'pat', b'path2', b'linkpath', b'mtime']), name(rnd) * rnd.choice([1, 1, 40]) + b'/p') for _ in range(rnd.randrange(1, 4)))
            out += tar_header(rnd, b'pax', len(recs), rnd.choice([b'x', b'g']), ustar=ustar) + pad(recs)
        elif k == 3:
            out += tar_header(rnd, b'huge', rnd.choice([2 * 1024 * 1024, 2**40, 2**64 - 5]), rnd.choice([b'x', b'L', b'0']), ustar=ustar, b256=True)
        flag = rnd.choice([b'0', b'\0', b'1', b'2', b'3', b'4', b'5', b'6', b'7', b'S', b'D'])
        nm = name(rnd)
        prefix = rnd.choice([b'', b'', b'pre/fix', b'p' * 155])
        size = len(data) if flag in (b'0', b'\0', b'7', b'S') or rnd.randrange(5) == 0 else 0
        out += tar_header(rnd, nm, size, flag, link=rnd.choice([b'', b'a.txt', b'l' * 100]), prefix=prefix,
                          ustar=ustar, b256=rnd.randrange(10) == 0) + pad(data[:size])
        if rnd.randrange(6) == 0:
            out += b'\0' * 512  # one zero block is not the end
    out += b'\0' * rnd.choice([0, 512, 1024, 10240])
    return out


# --- single compressed files and manifests ---

def make_gzip(rnd, payload):
    raw = gzip.compress(payload, mtime=0)
    flags = 0
    extra = b''
    if rnd.randrange(3):
        flags |= 0x08
        extra_name = name(rnd).replace(b'\0', b'') + b'\0'
    else:
        extra_name = b''
    fextra = b''
    if rnd.randrange(4) == 0:
        flags |= 0x04
        n = rnd.choice([0, 4, 600])
        fextra = struct.pack('<H', n) + rbytes(rnd, n)
    comment = b''
    if rnd.randrange(4) == 0:
        flags |= 0x10
        comment = b'a comment\0'
    extra = fextra + extra_name + comment
    return raw[:3] + bytes([flags]) + raw[4:10] + extra + raw[10:]


def make_jar(rnd):
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, 'w', zipfile.ZIP_DEFLATED) as z:
        manifest = rnd.choice([
            b'Manifest-Version: 1.0\r\nMain-Class: a.b.C\r\nClass-Path: lib/one.jar lib/tw\r\n o.jar\r\n\r\nName: x\r\nA: b\r\n',
            b'', b'\n\nA: b', b' leading: space\nB: c\n', b'Bad: \xff\xfe\nC: d\x00after\n', b'X: y' * 5000,
            b'K: v\t \nL: w\x0b\n',
        ])
        z.writestr('META-INF/MANIFEST.MF', manifest)
        for i in range(rnd.randrange(0, 5)):
            z.writestr('a/%d.class' % i, rbytes(rnd, rnd.randrange(0, 300)))
        if rnd.randrange(3) == 0:
            z.writestr('dir/', b'')
        if rnd.randrange(4) == 0:
            z.setpassword(b'x')
    return buf.getvalue()


def main():
    out, count, seed = sys.argv[1], int(sys.argv[2]), int(sys.argv[3])
    rnd = random.Random(seed)
    os.makedirs(out, exist_ok=True)
    for i in range(count):
        k = rnd.randrange(9)
        if k <= 1:
            data, ext = make_ar(rnd), '.a'
        elif k <= 3:
            data, ext = make_tar(rnd), '.tar'
        elif k == 4:
            payload = rnd.choice([b'', b'hello\n' * 100, rbytes(rnd, 70000), make_tar(rnd)])
            data, ext = make_gzip(rnd, payload), '.gz'
        elif k == 5:
            data, ext = bz2.compress(rbytes(rnd, rnd.randrange(0, 70000)) if rnd.randrange(2) else make_tar(rnd)), '.bz2'
        elif k == 6:
            fmt = rnd.choice([lzma.FORMAT_XZ, lzma.FORMAT_ALONE])
            data, ext = lzma.compress(rnd.choice([b'', b'text\n' * 300, make_tar(rnd), make_ar(rnd)]), format=fmt), '.xz'
        elif k == 7:
            data, ext = make_jar(rnd), '.jar'
        else:
            data, ext = rnd.choice([b'', b'\x1f', b'\x1f\x8b', b'BZh', b'MSCF' + bytes(40), b'\xed\xab\xee\xdb' + bytes(90),
                                    b'Rar!\x1a\x07\x00' + bytes(20), b'7z\xbc\xaf\x27\x1c' + bytes(30),
                                    b'\x28\xb5\x2f\xfd' + bytes(9), b'LZIP\x01' + bytes(20), rbytes(rnd, 600)]), '.bin'
        with open(os.path.join(out, 'l%d%s' % (i, ext)), 'wb') as f:
            f.write(data)


main()
