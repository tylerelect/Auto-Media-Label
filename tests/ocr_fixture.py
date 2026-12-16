#!/usr/bin/env python3
"""Generate local fixtures; optionally smoke-test native Apple OCR. No network/model downloads."""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile


def run(*args):
    subprocess.run([str(a) for a in args], check=True)


def capture(*args):
    return subprocess.check_output([str(a) for a in args], text=True)


def caption_images(out):
    """Render text with macOS when FFmpeg lacks its optional drawtext filter."""
    source = r'''
import AppKit
import Foundation
let labels = ["ALPHA 100", "ALPHA 101", "FLASH"]
for (index, label) in labels.enumerated() {
    let bitmap = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: 960, pixelsHigh: 540,
        bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
        colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: bitmap)
    NSColor.clear.setFill()
    NSRect(x: 0, y: 0, width: 960, height: 540).fill()
    let attributes: [NSAttributedString.Key: Any] = [
        .font: NSFont(name: "Arial", size: 70)!, .foregroundColor: NSColor.white]
    let size = (label as NSString).size(withAttributes: attributes)
    (label as NSString).draw(at: NSPoint(x: (960-size.width)/2, y: (540-size.height)/2),
                            withAttributes: attributes)
    NSGraphicsContext.restoreGraphicsState()
    try bitmap.representation(using: .png, properties: [:])!.write(
        to: URL(fileURLWithPath: CommandLine.arguments[1]).appendingPathComponent("caption-\(index).png"))
}
'''
    with tempfile.TemporaryDirectory() as temporary:
        source_path = Path(temporary) / 'captions.swift'
        source_path.write_text(source, encoding='utf-8')
        binary = Path(temporary) / 'captions'
        run('swiftc', '-module-cache-path', Path(temporary) / 'cache', source_path, '-o', binary)
        run(binary, out)


def mixed_dimensions(out):
    """Two silent captions, with a resolution change at the two-second boundary."""
    if not (out / 'caption-0.png').exists():
        if ' drawtext ' in capture('ffmpeg', '-hide_banner', '-filters'):
            for i, caption in enumerate(('ALPHA 100', 'ALPHA 101')):
                run('ffmpeg', '-v', 'error', '-n', '-f', 'lavfi',
                    '-i', 'color=c=black:s=960x540',
                    '-vf', f'drawtext=text={caption}:fontsize=70:fontcolor=white:x=(w-tw)/2:y=(h-th)/2',
                    '-frames:v', '1', out / f'caption-{i}.png')
        else:
            caption_images(out)
    for i, size in enumerate(('960:540', '640:360')):
        run('ffmpeg', '-v', 'error', '-n', '-loop', '1', '-i', out / f'caption-{i}.png',
            '-vf', f'scale={size},format=yuv420p', '-r', '10', '-t', '2',
            '-c:v', 'libx264', out / f'dimensions-{i}.mp4')
    (out / 'dimensions.txt').write_text(
        "file 'dimensions-0.mp4'\nfile 'dimensions-1.mp4'\n", encoding='utf-8')
    run('ffmpeg', '-v', 'error', '-n', '-f', 'concat', '-safe', '0', '-i', out / 'dimensions.txt',
        '-c', 'copy', out / 'changing-dimensions.mkv')
    sizes = json.loads(capture('ffprobe', '-v', 'error', '-select_streams', 'v:0', '-show_frames',
                               '-show_entries', 'frame=width,height', '-of', 'json', out / 'changing-dimensions.mkv'))
    assert {(frame['width'], frame['height']) for frame in sizes['frames']} == {(960, 540), (640, 360)}, sizes


def fixture(out):
    out.mkdir(parents=True, exist_ok=True)
    if any(out.iterdir()):
        raise RuntimeError('Fixture output directory must be empty')
    font = next((p for p in [Path('/System/Library/Fonts/Supplemental/Arial.ttf'),
                             Path('/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf')] if p.is_file()), None)
    if font is None:
        raise RuntimeError('Arial or DejaVu Sans is required for the synthetic fixture')
    speech = out / 'speech.wav'
    if shutil.which('say'):
        run('say', '-o', out / 'speech.aiff', 'Spoken message. Spoken message.')
        run('ffmpeg', '-v', 'error', '-n', '-i', out / 'speech.aiff', speech)
    elif shutil.which('espeak'):
        run('espeak', '-w', speech, 'Spoken message. Spoken message.')
    else:
        raise RuntimeError('Install/use local macOS say or espeak to generate actual speech')
    has_drawtext = ' drawtext ' in capture('ffmpeg', '-hide_banner', '-filters')
    captions = [('ALPHA 100', 'lt(t,2)+gte(t,4)'), ('ALPHA 101', 'gte(t,2)*lt(t,3)'),
                ('FLASH', 'gte(t,3.2)*lt(t,3.5)')]
    style = f'fontfile={font}:fontsize=70:fontcolor=white:x=(w-tw)/2:y=(h-th)/2'
    text = ','.join(f"drawtext={style}:text={caption}:enable='{enable}'" for caption, enable in captions)
    extra_inputs = []
    video_filter = ['-vf', text, '-map', '0:v']
    audio_filter = '[1:a]adelay=1000:all=1,apad=whole_dur=6[s];[2:a]volume=0.2[m];[s][m]amix=inputs=2:duration=longest[a]'
    if not has_drawtext:
        if not shutil.which('swiftc'):
            raise RuntimeError('FFmpeg drawtext or macOS Swift is required for captions')
        caption_images(out)
        extra_inputs = [item for i in range(3) for item in ('-loop', '1', '-i', out / f'caption-{i}.png')]
        for i, (_, enable) in enumerate(captions):
            previous = '0:v' if i == 0 else f'v{i}'
            audio_filter += f";[{previous}][{i+3}:v]overlay=enable='{enable}':shortest=1[v{i+1}]"
        video_filter = ['-map', '[v3]']
    # Delayed speech overlaps the first caption and number change. A synthesized
    # three-note tone tests sound timing, not guaranteed classifier taxonomy.
    run('ffmpeg', '-v', 'error', '-n', '-f', 'lavfi', '-i', 'color=c=black:s=960x540:r=30:d=6',
        '-i', speech, '-f', 'lavfi', '-i', 'aevalsrc=0.08*(sin(2*PI*261.63*t)+sin(2*PI*329.63*t)+sin(2*PI*392*t)):s=48000:d=6',
        *extra_inputs, '-filter_complex', audio_filter,
        *video_filter, '-map', '[a]', '-c:v', 'libx264', '-pix_fmt', 'yuv420p', '-c:a', 'aac', '-t', '6', out / 'captions.mp4')
    run('ffmpeg', '-v', 'error', '-n', '-i', out / 'captions.mp4', '-map', '0:v:0', '-an', '-c:v', 'copy', out / 'captions.mkv')
    for name, codec in (('captions.avi', 'mpeg4'), ('captions.webm', 'libvpx-vp9')):
        run('ffmpeg', '-v', 'error', '-n', '-i', out / 'captions.mp4',
            '-map', '0:v:0', '-an', '-c:v', codec, out / name)
    run('ffmpeg', '-v', 'error', '-n', '-i', out / 'captions.mp4', '-f', 'lavfi',
        '-i', 'anullsrc=d=8', '-map', '0:v:0', '-map', '1:a:0', '-c:v', 'copy',
        '-c:a', 'aac', out / 'audio-tail.mp4')
    run('ffmpeg', '-v', 'error', '-n', '-itsoffset', '2', '-i', out / 'captions.mp4',
        '-map', '0:v:0', '-an', '-c:v', 'copy', out / 'offset-positive.mov')
    mixed_dimensions(out)
    run('ffmpeg', '-v', 'error', '-n', '-i', out / 'captions.mp4', '-t', '0.4', '-an', '-c:v', 'libx264', out / 'short.mp4')
    run('ffmpeg', '-v', 'error', '-n', '-i', out / 'captions.mp4', '-an', '-vf', "select='if(lt(t,3),not(mod(n,3)),not(mod(n,7)))'", '-fps_mode', 'vfr', '-c:v', 'libx264', out / 'vfr.mp4')
    # New FFmpeg builds require the input display-rotation override. Verify that
    # the fixture actually carries a display matrix instead of assuming it does.
    if '-display_rotation' in capture('ffmpeg', '-hide_banner', '-h', 'full'):
        run('ffmpeg', '-v', 'error', '-n', '-display_rotation:v:0', '90', '-i', out / 'captions.mp4', '-an', '-c:v', 'copy', out / 'rotated.mov')
    else:
        run('ffmpeg', '-v', 'error', '-n', '-i', out / 'captions.mp4', '-an', '-c:v', 'copy', '-metadata:s:v:0', 'rotate=90', out / 'rotated.mov')
    rotation = json.loads(capture('ffprobe', '-v', 'error', '-select_streams', 'v:0', '-show_entries', 'stream_side_data=rotation', '-of', 'json', out / 'rotated.mov'))
    assert any(abs(side.get('rotation', 0)) == 90 for stream in rotation['streams'] for side in stream.get('side_data_list', [])), rotation
    (out / 'expected.srt').write_text('1\n00:00:01,000 --> 00:00:04,000\nSpoken message\n', encoding='utf-8')
    print(f'Fixtures: {out}')


def check(helper, path, expected=None, interval=1000):
    rows = [json.loads(line) for line in capture(helper, 'video-ocr', path, 'raw', str(interval)).splitlines()]
    profile, samples, finish = rows[0], rows[1:-1], rows[-1]
    assert finish['completed'] is True and finish['decode_ms'] >= 0 and finish['recognition_ms'] >= 0
    assert len(samples) == profile['expected_samples']
    assert profile['sample_interval_ms'] == interval
    assert [s['requested_ms'] for s in samples] == [i * interval for i in range(len(samples))]
    for s in samples:
        if s['status'] == 'ok':
            assert s['timestamp_ms'] <= s['requested_ms']
    if expected is not None:
        assert len(samples) == len(expected)
        for s, label in zip(samples, expected):
            detected = ' '.join(line['label'].upper() for line in s['text'])
            assert (label in detected if label else 'ALPHA' not in detected and 'FLASH' not in detected), (s, label)
        assert not any('FLASH' in line['label'].upper() for s in samples for line in s['text'])
    print(path.name, profile['expected_samples'], 'samples;', finish)


if __name__ == '__main__':
    p = argparse.ArgumentParser()
    p.add_argument('out', type=Path)
    p.add_argument('--helper', type=Path, help='compiled macOS native diagnostics binary')
    p.add_argument('--mixed-only', action='store_true', help='generate silent resolution-change and still OCR fixtures')
    args = p.parse_args()
    if args.mixed_only:
        if args.helper:
            p.error('--helper requires the full fixture set')
        args.out.mkdir(parents=True, exist_ok=True)
        if any(args.out.iterdir()):
            p.error('fixture output directory must be empty')
        mixed_dimensions(args.out)
    else:
        fixture(args.out)
    if args.helper:
        helper = args.helper.resolve()
        check(helper, args.out / 'captions.mp4', ['ALPHA 100','ALPHA 100','ALPHA 101','','ALPHA 100','ALPHA 100'])
        check(helper, args.out / 'audio-tail.mp4', ['ALPHA 100','ALPHA 100','ALPHA 101','','ALPHA 100','ALPHA 100'])
        check(helper, args.out / 'offset-positive.mov', ['ALPHA 100','ALPHA 100','ALPHA 101','','ALPHA 100','ALPHA 100'])
        check(helper, args.out / 'short.mp4', ['ALPHA 100'])
        check(helper, args.out / 'vfr.mp4')
        check(helper, args.out / 'rotated.mov')

        for interval in (500, 700, 2000, 333):
            check(helper, args.out / 'captions.mp4', interval=interval)
            check(helper, args.out / 'short.mp4', interval=interval)
