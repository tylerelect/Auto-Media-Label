#!/usr/bin/env python3
"""Score local vision benchmark artifacts against an approved clip manifest."""
import argparse
from collections import Counter, defaultdict
import json
import math
from pathlib import Path
from statistics import median


def read(path):
    return json.loads(path.read_text(encoding="utf-8"))


def stats(values, expected_clips):
    topics = defaultdict(Counter)
    tags = defaultdict(Counter)
    sf = defaultdict(Counter)
    warm, startup, first, peaks = [], [], [], []
    app_and_server_peaks = []
    clip_ids = set()
    unknown = 0
    for clip, expected, prediction, runs in values:
        clip_ids.add(clip)
        topics[expected["primary_category"]][prediction["primary_category"]] += 1
        sf[str(expected["sf_status"])][str(prediction["sf_status"])] += 1
        unknown += prediction["primary_category"] == "Unknown"
        wanted, found = set(expected["tags"]), set(prediction["tags"])
        for labels, outcome in ((wanted & found, "true_positive"),
                                (found - wanted, "false_positive"),
                                (wanted - found, "missed")):
            for tag in labels:
                tags[tag][outcome] += 1
        if runs:
            cold = runs["cold"]
            warm.extend(run["inference_ms"] for run in runs["warm"])
            startup.extend(run["startup_ms"] for run in cold)
            first.extend(run["inference_ms"] for run in cold)
            app_and_server_peaks.extend(run.get("app_and_server_peak_bytes") for run in cold + runs["warm"])
            peaks.extend(run["peak_bytes"] for run in cold + runs["warm"])
    for counts in tags.values():
        correct = counts["true_positive"]
        precision_base = correct + counts["false_positive"]
        recall_base = correct + counts["missed"]
        counts["precision"] = correct / precision_base if precision_base else None
        counts["recall"] = correct / recall_base if recall_base else None
    peak = max(peaks, default=None)
    return {
        "clips": len(clip_ids),
        "complete_clip_set": clip_ids == expected_clips,
        "predictions": len(values),
        "topic_accuracy": sum(row[topic] for topic, row in topics.items()) / len(values),
        "topic_confusion": dict(topics),
        "sf_confusion": dict(sf),
        "false_sf_on_non_sf": sf["False"]["True"],
        "false_playing": sum(tags[tag]["false_positive"] for tag in ("piano_playing", "organ_playing")),
        "unknown_rate": unknown / len(values),
        "tags": dict(tags),
        "startup_median_ms": median(startup) if startup else None,
        "first_inference_median_ms": median(first) if first else None,
        "warm_inference_median_ms": median(warm) if warm else None,
        "warm_inference_p95_ms": sorted(warm)[math.ceil(len(warm) * 0.95) - 1] if warm else None,
        "sampled_model_peak_bytes": peak,
        "sampled_app_and_server_peak_bytes": (
            max(app_and_server_peaks) if app_and_server_peaks and None not in app_and_server_peaks else None
        ),
        "model_peak_within_8_gb_target": peak <= 8_000_000_000 if peak is not None else None,
        "model_peak_within_12_gb_limit": peak <= 12_000_000_000 if peak is not None else None,
        # Preserve binary-unit fields for readers of older score reports.
        "model_peak_within_8_gib_target": peak <= 8 * 1024**3 if peak is not None else None,
        "model_peak_within_12_gib_limit": peak <= 12 * 1024**3 if peak is not None else None,
    }


def score(manifest_path):
    manifest = read(manifest_path)
    groups = defaultdict(list)
    clips = set()
    fingerprints = {}
    for clip in manifest["clips"]:
        clip_id = clip["id"]
        if clip_id in clips:
            raise ValueError(f"Duplicate clip ID {clip_id}")
        clips.add(clip_id)
        if not clip["reports"]:
            raise ValueError(f"Missing reports for {clip_id}")
        expected = clip["expected"]
        identity = None
        seen = set()
        for item in clip["reports"]:
            condition = item["condition"]
            candidate = item["candidate"]
            if condition not in {"W0", "W1", "W2"} or not candidate:
                raise ValueError(f"Invalid candidate or Whisper condition for {clip_id}")
            if (candidate, condition) in seen:
                raise ValueError(f"Duplicate candidate and condition for {clip_id}")
            seen.add((candidate, condition))
            report = read(manifest_path.parent / item["path"])
            current = tuple(report[field] for field in
                            ("key", "revision", "vision_id", "classification_id", "timestamps_ms"))
            if identity is not None and identity != current:
                raise ValueError(f"Reports for {clip_id} do not share source, frames and audio evidence")
            identity = current
            fingerprint = report["model_fingerprint"]
            if not fingerprint or fingerprints.setdefault(candidate, fingerprint) != fingerprint:
                raise ValueError(f"Model fingerprint differs for {candidate}")
            formats = sorted(result["format"] for result in report["results"])
            if formats != ["contact-sheet", "individual"]:
                raise ValueError(f"Missing or repeated image format for {clip_id}")
            group = (candidate, condition)
            for mode, field in (("speech-audio", "baseline"), ("apple-vision", "native_prediction"),
                                ("conditional", "conditional_prediction")):
                groups[group + (mode,)].append((clip_id, expected, report[field], None))
            for result in report["results"]:
                runs = result["runs"]
                if len(runs["cold"]) != 3 or len(runs["warm"]) != 3 or len(result["predictions"]) != 6:
                    raise ValueError(f"Incomplete benchmark for {clip_id}")
                mode = result["format"]
                for index, prediction in enumerate(result["predictions"]):
                    series = "cold" if index < 3 else "warm"
                    sample = runs[series][index % 3]
                    measured = {"cold": [sample], "warm": []} if index < 3 else {"cold": [], "warm": [sample]}
                    groups[group + (mode,)].append((clip_id, expected, prediction, measured))
    if not clips:
        raise ValueError("At least one approved clip is required")
    return {"approved_clips": len(clips), "results": [
        {"candidate": key[0], "condition": key[1], "mode": key[2], **stats(values, clips)}
        for key, values in sorted(groups.items())
    ]}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("manifest", type=Path)
    args = parser.parse_args()
    try:
        print(json.dumps(score(args.manifest), ensure_ascii=False, indent=2))
    except (KeyError, TypeError, ValueError, OSError) as error:
        parser.exit(1, f"{error}\n")
