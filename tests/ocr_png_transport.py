#!/usr/bin/env python3
"""Portable FFmpeg PNG/PTS fixture check. Not Rust or Apple Vision verification.
Run against an existing synthetic fixture directory; all writes are to a new
exclusive child directory. Only files created by this test may be removed.
"""
import hashlib
import json
import math
from pathlib import Path
import re
import struct
import subprocess
import sys
import tempfile
import threading
import zlib
from fractions import Fraction

LIMIT = 128 * 1024 * 1024


def png_frames(stream):
    while signature := stream.read(8):
        assert signature == b'\x89PNG\r\n\x1a\n'
        data = bytearray(signature)
        dims = None
        while True:
            header = stream.read(8)
            assert len(header) == 8
            length, kind = struct.unpack('>I4s', header)
            assert len(data) + 12 + length <= LIMIT
            payload = stream.read(length)
            crc = stream.read(4)
            assert len(payload) == length and len(crc) == 4
            assert zlib.crc32(kind + payload) == struct.unpack('>I', crc)[0]
            if dims is None:
                assert kind == b'IHDR' and length == 13
                dims = struct.unpack('>II', payload[:8])
                assert dims[0] * dims[1] * 4 <= LIMIT
            data.extend(header + payload + crc)
            if kind == b'IEND':
                assert length == 0
                yield bytes(data), dims
                break


def test_video(source, root, interval, keep):
    source_hash = hashlib.sha256(source.read_bytes()).hexdigest()
    meta = json.loads(subprocess.check_output(['ffprobe', '-v', 'error', '-show_format', '-show_streams', '-of', 'json', str(source)]))
    track = next(s for s in meta['streams'] if s['codec_type'] == 'video')
    origin = Fraction(meta['format'].get('start_time', '0'))
    duration = Fraction(meta['format']['duration'])
    track_end = Fraction(track.get('start_time', str(origin))) - origin + Fraction(track['duration']) if 'duration' in track else duration
    slots = math.ceil(duration * 1000 / interval)
    cmd = ['ffmpeg', '-nostdin', '-v', 'info', '-nostats', '-xerror', '-copyts', '-protocol_whitelist', 'file,pipe', '-i', str(source), '-map', f'0:{track["index"]}', '-an', '-sn', '-dn', '-vf', 'format=rgba,showinfo=checksum=0', '-fps_mode', 'passthrough', '-threads:v', '1', '-c:v', 'png', '-pix_fmt', 'rgba', '-f', 'image2pipe', 'pipe:1']
    # The synthetic clips are deliberately small; retain only sampled PNGs, not
    # all compressed images. Independent bounded production readers are in Rust.
    proc = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    logs = []
    worker = threading.Thread(target=lambda: logs.append(proc.stderr.read().decode()))
    worker.start()
    decoded = list(png_frames(proc.stdout))  # fixture-only; not production algorithm
    rc = proc.wait(timeout=120)
    worker.join()
    assert rc == 0, logs[0][-2000:]
    tb = re.search(r'config in time_base: (\d+)/(\d+)', logs[0])
    num, den = int(tb[1]), int(tb[2]); scale = Fraction(num, den)
    frames = []
    for line in logs[0].splitlines():
        if 'Parsed_showinfo' not in line or 'pts_time:' not in line or ' n:' not in line:
            continue
        m = re.search(r' n:\s*(\d+) pts:\s*(-?\d+).*?fmt:rgba.*? s:(\d+)x(\d+)', line)
        assert m, line
        frame_id, ticks, width, height = map(int, m.groups())
        assert frame_id == len(frames) and decoded[frame_id][1] == (width, height)
        d = re.search(r' duration:\s*(-?\d+)', line)
        frame_duration = int(d[1]) * scale if d and int(d[1]) > 0 else None
        frames.append((ticks, ticks * scale - origin, frame_duration))
    assert len(frames) == len(decoded) and all(a[1] <= b[1] for a,b in zip(frames, frames[1:]))
    run = root / f'{source.name}-{interval}-{int(keep)}'; run.mkdir()
    images = run / 'frames'; images.mkdir()
    missing = 0; retained = 0; total_bytes = 0
    with (run / 'frames.jsonl').open('x') as sidecar:
        for n in range(slots):
            requested = n * interval; t = Fraction(requested, 1000)
            record = dict(requested_ms=requested, timestamp_ms=None, frame_id=None, pts_ticks=None, time_base=None, origin_seconds=None, image_bytes=None, image_sha256=None, retained=False)
            candidates = [i for i, f in enumerate(frames) if 0 <= f[1] <= t]
            if candidates:
                i = candidates[-1]; ticks, pt, frame_duration = frames[i]
                bounds = [track_end] + ([frames[i+1][1]] if i+1 < len(frames) else []) + ([pt+frame_duration] if frame_duration else [])
                if t == pt or t < min(bounds):
                    data, dims = decoded[i]
                    if source.name == 'rotated.mov': assert dims == (540,960)
                    path = images / f'{requested:012}ms.png'
                    with path.open('xb') as f: f.write(data)
                    digest = hashlib.sha256(data).hexdigest()
                    assert hashlib.sha256(path.read_bytes()).hexdigest() == digest
                    record.update(timestamp_ms=math.floor(pt*1000+Fraction(1,2)),frame_id=i,pts_ticks=ticks,time_base=[num,den],origin_seconds=float(origin),image_bytes=len(data),image_sha256=digest,retained=keep)
                    total_bytes += len(data)
                    if keep: retained += 1
                    else: path.unlink()  # only the just-created disposable test PNG
            if record['frame_id'] is None: missing += 1
            sidecar.write(json.dumps(record)+'\n')
    assert slots > missing and len(list(images.iterdir())) == retained
    assert retained == (slots - missing if keep else 0)
    assert hashlib.sha256(source.read_bytes()).hexdigest() == source_hash
    records = [json.loads(line) for line in (run/'frames.jsonl').read_text().splitlines()]
    assert len(records) == slots and records[0]['timestamp_ms'] == 0
    print(f'PASS {source.name} interval={interval}ms retain={keep}: frames={len(frames)} slots={slots} missing={missing} retained={retained} PNG bytes={total_bytes}', flush=True)


if __name__ == '__main__':
    fixtures = Path(sys.argv[1]).resolve(strict=True)
    output = Path(tempfile.mkdtemp(prefix='png-transport-', dir=fixtures.parent))
    for name, interval, keep in [('captions.mp4',500,True),('captions.mkv',700,False),('short.mp4',1000,True),('vfr.mp4',700,True),('rotated.mov',1000,False)]:
        test_video(fixtures/name, output, interval, keep)
    print('Synthetic outputs retained:', output)
