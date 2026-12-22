#!/usr/bin/env python3
"""Compare existing transcripts with a human reference. Runs no inference."""
import argparse
import json
import re
from pathlib import Path

TIME = re.compile(r"(\d+):(\d\d):(\d\d)[,.](\d\d\d)")
WORDS = re.compile(r"\w+(?:['’]\w+)*", re.UNICODE)


def milliseconds(value):
    match = TIME.fullmatch(value.strip())
    if not match:
        raise ValueError(f"Invalid timestamp: {value}")
    h, m, s, ms = map(int, match.groups())
    if m >= 60 or s >= 60:
        raise ValueError(f"Invalid timestamp: {value}")
    return ((h * 60 + m) * 60 + s) * 1000 + ms


def read_transcript(path):
    text = Path(path).read_text(encoding="utf-8-sig")
    if Path(path).suffix.lower() != ".srt":
        return [(None, None, text)]
    cues = []
    for block in re.split(r"\n\s*\n", text.replace("\r\n", "\n").strip()):
        if not block:
            continue
        lines = block.splitlines()
        if len(lines) < 3 or " --> " not in lines[1]:
            raise ValueError(f"Invalid SRT block in {path}")
        start, end = map(milliseconds, lines[1].split(" --> "))
        if end < start or (cues and start < cues[-1][0]):
            raise ValueError(f"Invalid SRT order in {path}")
        cues.append((start, end, " ".join(lines[2:])))
    return cues


def tokens(cues):
    return [(word.casefold().replace("’", "'"), start, end)
            for start, end, text in cues for word in WORDS.findall(text)]


def align(reference, hypothesis, quiet_indices):
    # Track quiet matches in each cell; memory grows linearly in hypothesis length.
    previous = [(j, 0, 0, j, 0) for j in range(len(hypothesis) + 1)]
    for i, (word, _, _) in enumerate(reference, 1):
        current = [(i, 0, i, 0, 0)]
        for j, (candidate, _, _) in enumerate(hypothesis, 1):
            cost, sub, delete, insert, quiet_matches = previous[j - 1]
            same = word == candidate
            diagonal = (cost + (not same), sub + (not same), delete, insert,
                        quiet_matches + (same and i - 1 in quiet_indices))
            cost, sub, delete, insert, quiet_matches = previous[j]
            deletion = (cost + 1, sub, delete + 1, insert, quiet_matches)
            cost, sub, delete, insert, quiet_matches = current[j - 1]
            insertion = (cost + 1, sub, delete, insert + 1, quiet_matches)
            current.append(min((diagonal, deletion, insertion), key=lambda cell: cell[0]))
        previous = current
    return previous[-1]


def union(intervals):
    result = []
    for start, end in sorted(intervals):
        if end <= start:
            continue
        if result and start <= result[-1][1]:
            result[-1] = (result[-1][0], max(end, result[-1][1]))
        else:
            result.append((start, end))
    return result


def score(reference, candidate, quiet):
    ref, hyp = tokens(reference), tokens(candidate)
    quiet_indices = {i for i, (_, a, b) in enumerate(ref)
                     if a is not None and any(a < y and x < b for x, y in quiet)}
    errors, sub, delete, insert, quiet_matches = align(ref, hyp, quiet_indices)
    timed = bool(reference and candidate and reference[0][0] is not None
                 and candidate[0][0] is not None)
    false_ms = None
    if timed:
        truth = union((a, b) for a, b, _ in reference)
        predicted = union((a, b) for a, b, _ in candidate)
        false_ms = sum(b - a - sum(max(0, min(b, y) - max(a, x)) for x, y in truth)
                       for a, b in predicted)
    return {"reference_words": len(ref), "hypothesis_words": len(hyp),
            "wer": errors / len(ref) if ref else None,
            "substitutions": sub, "deletions": delete, "insertions": insert,
            "quiet_word_recall": quiet_matches / len(quiet_indices)
            if quiet_indices else None,
            "speech_outside_reference_ms": false_ms}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("reference", help="Human reference TXT or SRT")
    parser.add_argument("--candidate", action="append", required=True, metavar="NAME=PATH")
    parser.add_argument("--metrics", action="append", default=[], metavar="NAME=JSON_PATH",
                        help="Optional measured runtime, peak memory, thermal and fallback data")
    parser.add_argument("--quiet-ranges", help="JSON array of [start_ms, end_ms] reference intervals")
    args = parser.parse_args()
    reference = read_transcript(args.reference)
    quiet = json.loads(Path(args.quiet_ranges).read_text()) if args.quiet_ranges else []
    metrics = {}
    for item in args.metrics:
        name, path = item.split("=", 1)
        metrics[name] = json.loads(Path(path).read_text())
    results = {}
    for item in args.candidate:
        name, path = item.split("=", 1)
        if name in results:
            parser.error(f"Duplicate candidate: {name}")
        results[name] = score(reference, read_transcript(path), quiet)
        if name in metrics:
            results[name]["measured_metrics"] = metrics[name]
    print(json.dumps(results, indent=2, ensure_ascii=False))


if __name__ == "__main__":
    main()
