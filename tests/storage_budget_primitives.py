#!/usr/bin/env python3
"""Disposable POSIX/SQLite mechanism checks, not Rust integration tests."""
import os
import pathlib
import resource
import sqlite3
import subprocess
import sys
import tempfile

with tempfile.TemporaryDirectory(prefix='media-label-storage-primitives-') as tmp:
    base = pathlib.Path(tmp)
    output = base / 'output'
    output.mkdir()
    fd = os.open(output, os.O_RDONLY | os.O_DIRECTORY)
    try:
        output.rename(base / 'original')
        output.mkdir()
        assert os.fstat(fd).st_ino != output.stat().st_ino
        leaf = os.open('new', os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600, dir_fd=fd)
        os.close(leaf)
        assert (base / 'original/new').is_file() and not (output / 'new').exists()
        try:
            os.close(os.open('new', os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600, dir_fd=fd))
            raise AssertionError('exclusive create unexpectedly succeeded')
        except FileExistsError:
            pass
        print('PASS: descriptor-relative exclusive create does not follow replacement directory')
    finally:
        os.close(fd)

    db = base / 'bounded.sqlite'
    with sqlite3.connect(db) as conn:
        conn.execute('PRAGMA page_size=4096')
        conn.execute('PRAGMA journal_mode=MEMORY')
        conn.execute('PRAGMA temp_store=MEMORY')
        assert conn.execute('PRAGMA max_page_count=8').fetchone()[0] == 8
        conn.execute('CREATE TABLE data (v BLOB)')
        conn.commit()
        try:
            conn.execute('INSERT INTO data VALUES (zeroblob(65536))')
            conn.commit()
            raise AssertionError('SQLite exceeded page ceiling')
        except sqlite3.OperationalError as e:
            assert e.sqlite_errorcode == sqlite3.SQLITE_FULL, e
            conn.rollback()
        assert conn.execute('SELECT count(*) FROM data').fetchone()[0] == 0
        assert db.stat().st_size <= 8 * 4096
    print('PASS: SQLite page ceiling rejects oversized transaction and rolls back')

    cap = 64 * 1024
    child = base / 'child.bin'
    snippet = '''import resource, signal, sys
signal.signal(signal.SIGXFSZ, signal.SIG_IGN)
resource.setrlimit(resource.RLIMIT_FSIZE, (65536, 65536))
with open(sys.argv[1], 'xb', buffering=0) as f:
    try:
        while True: f.write(b'x' * 4096)
    except OSError:
        sys.exit(23)
'''
    result = subprocess.run([sys.executable, '-c', snippet, str(child)], timeout=10)
    assert result.returncode == 23 and child.stat().st_size == cap
    print('PASS: child RLIMIT_FSIZE caps newly created file; incomplete output retained')
print('Portable storage primitive checks passed; no Rust or physical mount acceptance implied.')
