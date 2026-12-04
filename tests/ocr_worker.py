#!/usr/bin/env python3
"""Mac-only protocol 2 acceptance test. Use a local caption fixture and built helper."""
import argparse
import json
import struct
import subprocess
from pathlib import Path


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("helper", type=Path)
    parser.add_argument("video", type=Path)
    args = parser.parse_args()
    helper = str(args.helper.resolve())
    profile = json.loads(subprocess.check_output([helper, "ocr-profile"], timeout=30))
    assert profile["raw_frame_protocol"] == 2, profile
    # Extract two differently labeled, fixed-size images, never touch the original.
    width, height = 960, 540
    frames = [subprocess.check_output([
        "ffmpeg", "-nostdin", "-v", "error", "-ss", str(t), "-i", str(args.video),
        "-map", "0:v:0", "-frames:v", "1", "-vf", f"scale={width}:{height}",
        "-pix_fmt", "bgra", "-c:v", "rawvideo", "-threads:v", "1", "-f", "rawvideo", "pipe:1"
    ], timeout=30) for t in (0, 2)]
    for frame in frames:
        assert len(frame) == width * height * 4
    for mode in ("raw", "corrected"):
        # Compare textual candidates with the one-shot diagnostic.
        baseline = [json.loads(subprocess.check_output([
            helper, "ocr-raw", str(width), str(height), mode
        ], input=frame, timeout=120)) for frame in frames]
        packet = b"".join(struct.pack(">II", width, height) + frame for frame in frames + frames[:1])
        output = subprocess.check_output([helper, "ocr-raw-stream", mode], input=packet, timeout=360)
        results = [json.loads(line) for line in output.splitlines()]
        assert len(results) == 3
        def labels(lines):
            return sorted((line["label"], tuple(sorted(a["label"] for a in line["alternatives"]))) for line in lines)
        assert labels(results[0]) == labels(baseline[0]) == labels(results[2])
        assert labels(results[1]) == labels(baseline[1])
        assert any("ALPHA 100" in line["label"].upper() for line in results[0])
        assert any("ALPHA 101" in line["label"].upper() for line in results[1])
    for bad in (b"\x00", struct.pack(">II", 2, 2) + b"\x00", struct.pack(">II", 16384, 16384)):
        result = subprocess.run([helper, "ocr-raw-stream", "raw"], input=bad,
                                stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=30)
        assert result.returncode != 0 and not result.stdout, result
    print("PASS: persistent OCR, changed/repeated text, truncated and oversized input")


if __name__ == "__main__":
    main()
