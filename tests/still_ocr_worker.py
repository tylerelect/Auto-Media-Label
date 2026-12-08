#!/usr/bin/env python3
"""Synthetic still OCR fixture generation (portable), optional actual macOS helper acceptance.
Only creates a fresh temporary directory. Requires Pillow; never contacts a source library.
"""
import argparse, hashlib, json, pathlib, subprocess, tempfile
from PIL import Image, ImageDraw, ImageFont


def main():
    p = argparse.ArgumentParser()
    p.add_argument('--helper', type=pathlib.Path)
    args = p.parse_args()
    root = pathlib.Path(tempfile.mkdtemp(prefix='media-label-still-'))
    try:
        font = ImageFont.truetype('DejaVuSans.ttf', 96)
    except OSError:
        font = ImageFont.truetype('/System/Library/Fonts/Supplemental/Arial.ttf', 96)
    img = Image.new('RGB', (960, 360), 'white')
    ImageDraw.Draw(img).text((40, 100), 'ALPHA 100', fill='black', font=font)
    img.save(root / 'sample.png')
    img.save(root / 'sample.jpg', quality=95)
    exif = Image.Exif(); exif[274] = 6
    img.transpose(Image.Transpose.ROTATE_90).save(root / 'rotated.jpg', quality=95, exif=exif)
    img.save(root / 'animated.png', save_all=True, append_images=[Image.new('RGB', img.size, 'black')], duration=100, loop=0)
    (root / 'broken.png').write_bytes(b'\x89PNG\r\n\x1a\nnot an image')
    # Sparse file tests the encoded-byte limit without allocating a huge buffer.
    with (root / 'oversize.png').open('xb') as f:
        f.truncate(128 * 1024 * 1024 + 1)
    valid = [root / n for n in ('sample.png', 'sample.jpg', 'rotated.jpg')]
    invalid = [root / n for n in ('animated.png', 'broken.png', 'oversize.png')]
    img.save(root / 'sample.tiff')
    img.save(root / 'sample.webp', lossless=True)
    valid.extend([root / 'sample.tiff', root / 'sample.webp'])
    if args.helper:
        heic = root / 'sample.heic'
        subprocess.run(
            ['/usr/bin/sips', '-s', 'format', 'heic', str(valid[0]), '--out', str(heic)],
            check=True, capture_output=True, timeout=30,
        )
        valid.append(heic)
    hashes = {f: hashlib.file_digest(f.open('rb'), 'sha256').hexdigest() for f in valid + invalid}
    with Image.open(valid[2]) as im:
        assert im.getexif()[274] == 6
    with Image.open(invalid[0]) as im:
        assert im.n_frames == 2
    print('Synthetic still fixtures:', [f.name for f in valid + invalid], root)
    if args.helper:
        helper = str(args.helper.resolve())
        profile = json.loads(subprocess.check_output([helper, 'ocr-profile'], timeout=30))
        assert profile['still_image_validation'] == 1 and profile['image_file_protocol'] == 1
        for mode in ('raw', 'corrected'):
            output = subprocess.check_output([helper, 'ocr-image-stream', mode], input=''.join(json.dumps(str(f))+'\n' for f in valid).encode(), timeout=360)
            results = [json.loads(line) for line in output.splitlines()]
            assert len(results) == len(valid)
            for lines in results:
                assert any('ALPHA 100' in line['label'].upper() for line in lines), lines
            for bad in invalid:
                result = subprocess.run([helper, 'ocr-image-stream', mode], input=(json.dumps(str(bad))+'\n').encode(), capture_output=True, timeout=60)
                assert result.returncode != 0 and not result.stdout, (bad, result)
        print('PASS: actual native still image OCR, rotation, persistent protocol and invalid inputs')
    else:
        print('Native OCR NOT RUN (no --helper). Fixture generation is not recognition verification.')
    assert all(hashlib.file_digest(f.open('rb'), 'sha256').hexdigest() == h for f, h in hashes.items())
    print('PASS: all input fixture hashes unchanged')

if __name__ == '__main__':
    main()
