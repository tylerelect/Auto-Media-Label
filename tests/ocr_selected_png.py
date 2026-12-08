#!/usr/bin/env python3
"""Portable selected-frame PNG transport check, NOT Rust or native OCR execution.
Uses the earlier all-frame PNG sampler as an independent slot/PTS reference.
Sends only unique selected decoded BGRA frames to one persistent FFmpeg encoder.
Checks exact pixels, original ticks, clean shutdown, and no source modification.
"""
import hashlib
import io
import json
import os
from pathlib import Path
import re
import select
import subprocess
import sys
import tempfile
import threading
import time
from PIL import Image
from ocr_png_transport import png_frames, test_video


class DeadlinePipe:
    def __init__(self, pipe):
        self.fd = pipe.fileno()

    def read(self, count):
        end = time.monotonic() + 30
        data = bytearray()
        while len(data) < count:
            remaining = end - time.monotonic()
            if remaining <= 0 or not select.select([self.fd], [], [], remaining)[0]:
                raise TimeoutError('PNG encoder response stalled')
            chunk = os.read(self.fd, count - len(data))
            if not chunk:
                break
            data.extend(chunk)
        return bytes(data)


def decode_one(source, root, interval, keep):
    test_video(source, root, interval, keep)
    reference = root / f'{source.name}-{interval}-{int(keep)}'
    records = [json.loads(line) for line in (reference / 'frames.jsonl').read_text().splitlines()]
    targets = {row['frame_id']: row for row in records if row['frame_id'] is not None}
    source_hash = hashlib.sha256(source.read_bytes()).hexdigest()
    meta = json.loads(subprocess.check_output(['ffprobe', '-v', 'error', '-show_streams', '-of', 'json', str(source)]))
    track = next(s for s in meta['streams'] if s['codec_type'] == 'video')
    w, h = track['width'], track['height']
    rotation = next((abs(int(s.get('rotation', 0))) for s in track.get('side_data_list', []) if 'rotation' in s), 0)
    if rotation % 180 == 90:
        w, h = h, w
    count = w * h * 4
    decode_args = ['ffmpeg', '-nostdin', '-v', 'info', '-nostats', '-xerror', '-copyts', '-protocol_whitelist', 'file,pipe', '-i', str(source), '-map', f'0:{track["index"]}', '-an', '-sn', '-dn', '-vf', 'format=bgra,showinfo=checksum=0', '-fps_mode', 'passthrough', '-threads:v', '1', '-c:v', 'rawvideo', '-pix_fmt', 'bgra', '-f', 'rawvideo', 'pipe:1']
    encode_args = ['ffmpeg', '-hide_banner', '-loglevel', 'error', '-nostdin', '-xerror', '-protocol_whitelist', 'pipe', '-f', 'rawvideo', '-pixel_format', 'bgra', '-video_size', f'{w}x{h}', '-framerate', '1', '-probesize', '32', '-analyzeduration', '0', '-i', 'pipe:0', '-an', '-threads:v', '1', '-c:v', 'png', '-pix_fmt', 'rgba', '-f', 'image2pipe', '-flush_packets', '1', 'pipe:1']
    with subprocess.Popen(decode_args, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as decoder, subprocess.Popen(encode_args, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as encoder:
        logs = []
        thread = threading.Thread(target=lambda: logs.append(decoder.stderr.read().decode()))
        thread.start()
        png = png_frames(DeadlinePipe(encoder.stdout))
        decoded = encoded = 0
        bytes_written = []
        try:
            while raw := decoder.stdout.read(count):
                assert len(raw) == count, 'Truncated raw frame'
                if decoded in targets:
                    encoder.stdin.write(raw)
                    encoder.stdin.flush()
                    payload, dims = next(png)
                    assert dims == (w, h)
                    expected = Image.frombytes('RGBA', (w, h), raw, 'raw', 'BGRA')
                    actual = Image.open(io.BytesIO(payload)).convert('RGBA')
                    assert expected.tobytes() == actual.tobytes(), 'Lossless pixel mismatch'
                    if keep:
                        path = reference / 'frames' / f'{targets[decoded]["requested_ms"]:012}ms.png'
                        with Image.open(path) as baseline:
                            assert baseline.convert('RGBA').tobytes() == actual.tobytes(), 'All-frame PNG and selected PNG differ'
                    encoded += 1
                    bytes_written.append(len(payload))
                decoded += 1
            assert decoder.wait(timeout=30) == 0
            thread.join(timeout=30)
            assert not thread.is_alive()
            encoder.stdin.close()
            assert next(png, None) is None, 'Extra unrequested PNG'
            assert encoder.wait(timeout=30) == 0 and not encoder.stderr.read()
        finally:
            for child in (decoder, encoder):
                if child.poll() is None:
                    child.kill()
                    child.wait(timeout=10)
            thread.join(timeout=10)
    metadata = {}
    for line in logs[0].splitlines():
        if 'Parsed_showinfo' in line and 'pts_time:' in line and ' n:' in line:
            m = re.search(r' n:\s*(\d+) pts:\s*(-?\d+).*?fmt:bgra.*? s:(\d+)x(\d+)', line)
            assert m, line
            number, ticks, width, height = map(int, m.groups())
            assert number == len(metadata) and (width, height) == (w, h)
            metadata[number] = ticks
    assert len(metadata) == decoded
    assert encoded == len(targets) and encoded < decoded
    assert all(metadata[i] == row['pts_ticks'] for i, row in targets.items())
    assert hashlib.sha256(source.read_bytes()).hexdigest() == source_hash
    print(f'PASS selected PNG {source.name}: decoded={decoded}, encoded={encoded}, slots={len(records)}, encoded_bytes={sum(bytes_written)}, largest={max(bytes_written)}; pixels and original ticks match', flush=True)


if __name__ == '__main__':
    fixtures = Path(sys.argv[1]).resolve(strict=True)
    root = Path(tempfile.mkdtemp(prefix='selected-png-', dir=fixtures.parent))
    for name, interval, keep in [('captions.mp4', 500, True), ('captions.mkv', 700, False), ('short.mp4', 1000, True), ('vfr.mp4', 700, True), ('rotated.mov', 1000, False)]:
        decode_one(fixtures / name, root, interval, keep)
    print('Synthetic reference outputs retained:', root)
