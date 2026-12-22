import importlib.util
from pathlib import Path
import unittest

SPEC = importlib.util.spec_from_file_location(
    "score_transcripts", Path(__file__).resolve().parents[1] / "scripts/score-transcripts.py"
)
SCORER = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(SCORER)


class TranscriptScoreTests(unittest.TestCase):
    def test_edits_and_quiet_recall(self):
        result = SCORER.score(
            [(0, 1000, "one two"), (2000, 3000, "three four")],
            [(0, 1000, "one five"), (2000, 3500, "three")],
            [(2000, 3000)],
        )
        self.assertEqual(result["substitutions"], 1)
        self.assertEqual(result["deletions"], 1)
        self.assertEqual(result["quiet_word_recall"], 0.5)
        self.assertEqual(result["speech_outside_reference_ms"], 500)

    def test_empty_reference_has_no_wer(self):
        result = SCORER.score([(None, None, "")], [(None, None, "hello")], [])
        self.assertIsNone(result["wer"])
        self.assertEqual(result["insertions"], 1)
        self.assertIsNone(result["speech_outside_reference_ms"])


if __name__ == "__main__":
    unittest.main()
