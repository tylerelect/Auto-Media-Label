import importlib.util
from pathlib import Path
import unittest

spec = importlib.util.spec_from_file_location('score_media_form', Path(__file__).resolve().parents[1] / 'scripts' / 'score-media-form.py')
score = importlib.util.module_from_spec(spec)
spec.loader.exec_module(score)


class MediaFormScoreTests(unittest.TestCase):
    def fixture(self):
        labels = score.CLASSES
        refs = [{'id': 'dev', 'group': 'dev', 'split': 'development', 'label': labels[0], 'ocr_worthy': True}]
        refs.extend({'id': str(i), 'group': str(i), 'split': 'heldout', 'label': label, 'ocr_worthy': i != 4} for i, label in enumerate(labels))
        preds = [{'id': str(i), 'label': label, 'ocr_action': 'review'} for i, label in enumerate(labels)]
        return {'schema': 1, 'items': refs}, {'schema': 1, 'model_fingerprint': 'a'*64, 'items': preds}

    def test_abstention_and_small_sample(self):
        ref, pred = self.fixture()
        report = score.evaluate(ref, pred)
        self.assertEqual(report['strict_accuracy_abstentions_count_as_errors']['numerator'], 6)
        self.assertEqual(report['abstentions'], 1)
        self.assertEqual(report['covered_accuracy']['rate'], 1.)
        self.assertFalse(report['numeric_tag_gate'])
        self.assertFalse(report['automation_authorized'])
        self.assertEqual(report['per_class'][score.UNKNOWN]['support'], 1)

    def test_false_exclusion_is_not_hidden_by_review(self):
        ref, pred = self.fixture()
        pred['items'][0]['ocr_action'] = 'exclude'
        pred['items'][1]['ocr_action'] = 'recommend'
        report = score.evaluate(ref, pred)
        self.assertEqual(report['false_exclusion_rate']['numerator'], 1)
        self.assertEqual(report['false_exclusion_rate']['denominator'], 6)
        self.assertEqual(report['ocr_worthy_recommended']['numerator'], 1)

    def test_reject_leakage_missing_and_duplicate_predictions(self):
        ref, pred = self.fixture()
        ref['items'][1]['group'] = 'dev'
        with self.assertRaisesRegex(ValueError, 'leakage'):
            score.evaluate(ref, pred)
        ref, pred = self.fixture()
        pred['items'].pop()
        with self.assertRaisesRegex(ValueError, 'cover exactly'):
            score.evaluate(ref, pred)
        ref, pred = self.fixture()
        pred['items'].append(pred['items'][0])
        with self.assertRaisesRegex(ValueError, 'Duplicate'):
            score.evaluate(ref, pred)

    def test_reject_whitespace_in_group_and_ids(self):
        ref, pred = self.fixture()
        ref['items'][1]['group'] = 'dev '
        with self.assertRaisesRegex(ValueError, 'group/split'):
            score.evaluate(ref, pred)
        ref, pred = self.fixture()
        pred['items'][0]['id'] = ' 0'
        with self.assertRaisesRegex(ValueError, 'Invalid prediction ID'):
            score.evaluate(ref, pred)

    def test_wilson_requires_support(self):
        self.assertIsNone(score.metric(0, 0)['rate'])
        self.assertLess(score.metric(10, 10)['wilson_95'][0], .99)
        self.assertGreaterEqual(score.metric(500, 500)['wilson_95'][0], .99)

    def test_category_tag_and_confidence_metrics(self):
        ref, pred = self.fixture()
        for row in ref['items']:
            row.update(primary_category='Other', tags=['speech', 'music'])
        for row in pred['items']:
            row.update(primary_category='Other', tags=['speech', 'incorrect'],
                       tag_confidences={'speech': .9, 'incorrect': .8})
        pred['items'][0]['primary_category'] = 'Unknown'
        report = score.evaluate(ref, pred)['categories_and_tags']
        self.assertEqual(report['primary_category_accuracy']['numerator'], 6)
        self.assertEqual(report['tag_micro_precision']['rate'], .5)
        self.assertEqual(report['tag_micro_recall']['rate'], .5)
        self.assertAlmostEqual(report['tag_confidence_brier_score'], .325)
        self.assertEqual(report['per_tag']['incorrect']['precision']['rate'], 0.)
        del pred['items'][0]['tags']
        with self.assertRaisesRegex(ValueError, 'invalid tags'):
            score.evaluate(ref, pred)


if __name__ == '__main__':
    unittest.main()
