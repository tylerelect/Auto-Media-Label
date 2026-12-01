import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


SCORER = Path(__file__).resolve().parents[1] / "scripts" / "score-vision.py"


class VisionScoreTest(unittest.TestCase):
    def test_memory_units_and_comparison_inputs(self):
        prediction = {"primary_category": "Other", "sf_status": False, "tags": []}
        run = {"startup_ms": 1, "inference_ms": 1, "peak_bytes": 8_100_000_000}
        results = [
            {"format": mode, "predictions": [prediction] * 6,
             "runs": {"warm": [run] * 3, "cold": [run] * 3}}
            for mode in ("individual", "contact-sheet")
        ]
        report = dict(key="clip", revision="1", vision_id="frames", classification_id=None,
                      timestamps_ms=[100], baseline=prediction, native_prediction=prediction,
                      conditional_prediction=prediction, results=results, model_fingerprint="first")
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            manifest = root / "manifest.json"
            entries = [{"candidate": "candidate", "condition": condition, "path": condition}
                       for condition in ("W0", "W1")]
            manifest.write_text(json.dumps({"clips": [
                {"id": "clip", "expected": prediction, "reports": entries}]}))
            for entry in entries:
                (root / entry["path"]).write_text(json.dumps(report))

            def score():
                return subprocess.run([sys.executable, SCORER, manifest], capture_output=True, text=True)

            scored = score()
            self.assertEqual(scored.returncode, 0, scored.stderr)
            result = next(row for row in json.loads(scored.stdout)["results"] if row["mode"] == "individual")
            self.assertFalse(result["model_peak_within_8_gb_target"])
            self.assertTrue(result["model_peak_within_8_gib_target"])
            (root / "W1").write_text(json.dumps(dict(report, model_fingerprint="second")))
            self.assertIn("Model fingerprint differs", score().stderr)
            (root / "W1").write_text(json.dumps(dict(report, results=results[:1])))
            self.assertIn("Missing or repeated image format", score().stderr)


if __name__ == "__main__":
    unittest.main()
