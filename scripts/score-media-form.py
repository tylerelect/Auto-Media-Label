#!/usr/bin/env python3
"""Evaluate one frozen classifier on an explicitly labeled held-out corpus.

Inputs are local JSON files; no inference, mutation, model downloads or media reads.
Unknown predictions count as abstentions and errors in strict accuracy. A numeric
pass is evidence only, never authorization to enable automation.
"""
import argparse
from collections import Counter
import json
import math
from pathlib import Path

CLASSES = tuple('media-form:' + name for name in (
    'reel', 'journal', 'screen-recording', 'still-image', 'audio-only', 'other', 'unknown'))
UNKNOWN = CLASSES[-1]
ACTIONS = ('recommend', 'review', 'exclude')
Z = 1.959963984540054


def require(condition, message):
    if not condition:
        raise ValueError(message)


def metric(success, total):
    if not total:
        return {'numerator': success, 'denominator': total, 'rate': None, 'wilson_95': None}
    p = success / total
    denom = 1 + Z * Z / total
    mid = (p + Z * Z / (2 * total)) / denom
    radius = Z * math.sqrt(p * (1 - p) / total + Z * Z / (4 * total * total)) / denom
    return {'numerator': success, 'denominator': total, 'rate': p,
            'wilson_95': [max(0., mid - radius), min(1., mid + radius)]}


def unique_records(rows, description):
    require(isinstance(rows, list), f'{description} must be a list')
    out = {}
    for row in rows:
        require(isinstance(row, dict) and isinstance(row.get('id'), str) and row['id'] and row['id'] == row['id'].strip(), f'Invalid {description} ID')
        require(row['id'] not in out, f'Duplicate {description} ID: {row["id"]}')
        out[row['id']] = row
    return out


def evaluate_categories_and_tags(refs, preds, heldout):
    matrix = {}
    tags = Counter()
    expected = Counter()
    found = Counter()
    confidence = []
    correct = covered = 0
    for id_ in sorted(heldout):
        ref, pred = refs[id_], preds[id_]
        category, prediction = ref.get('primary_category'), pred.get('primary_category')
        require(all(isinstance(value, str) and value.strip() for value in (category, prediction)),
                f'Missing primary category: {id_}')
        matrix.setdefault(category, Counter())[prediction] += 1
        covered += prediction != 'Unknown'
        correct += prediction == category and prediction != 'Unknown'
        sets = []
        for row in (ref, pred):
            values = row.get('tags')
            require(isinstance(values, list) and all(isinstance(tag, str) and tag.strip() for tag in values),
                    f'Missing or invalid tags: {id_}')
            sets.append(set(values))
        wanted, actual = sets
        expected.update(wanted)
        found.update(actual)
        tags.update(wanted & actual)
        scores = pred.get('tag_confidences', {})
        require(isinstance(scores, dict) and set(scores) <= actual, f'Confidence must refer to predicted tags: {id_}')
        for tag, value in scores.items():
            require(type(value) in (int, float) and 0 <= value <= 1, f'Invalid tag confidence: {id_}')
            confidence.append((value, tag in wanted))
    return {
        'primary_category_accuracy': metric(correct, len(heldout)),
        'primary_category_coverage': metric(covered, len(heldout)),
        'primary_category_confusion': matrix,
        'tag_micro_precision': metric(sum(tags.values()), sum(found.values())),
        'tag_micro_recall': metric(sum(tags.values()), sum(expected.values())),
        'per_tag': {tag: {'precision': metric(tags[tag], found[tag]), 'recall': metric(tags[tag], expected[tag])}
                    for tag in sorted(expected.keys() | found.keys())},
        'tag_confidence_coverage': metric(len(confidence), sum(found.values())),
        'tag_confidence_brier_score': (sum((score - match) ** 2 for score, match in confidence) / len(confidence)
                                       if confidence else None),
    }


def evaluate(corpus, predictions):
    require(corpus.get('schema') == 1 and predictions.get('schema') == 1, 'Unsupported schema')
    model = predictions.get('model_fingerprint')
    require(isinstance(model, str) and len(model) == 64 and all(c in '0123456789abcdef' for c in model), 'Missing or invalid frozen model fingerprint')
    refs = unique_records(corpus.get('items'), 'reference')
    preds = unique_records(predictions.get('items'), 'prediction')
    groups = {}
    development = set()
    heldout = set()
    for id_, row in refs.items():
        group, split = row.get('group'), row.get('split')
        require(isinstance(group, str) and group and group == group.strip() and split in ('development', 'heldout'), f'Invalid group/split: {id_}')
        require(group not in groups or groups[group] == split, f'Source-group leakage: {group}')
        groups[group] = split
        require(row.get('label') in CLASSES, f'Invalid reference label: {id_}')
        require(type(row.get('ocr_worthy')) is bool, f'Missing human OCR-worthiness label: {id_}')
        (development if split == 'development' else heldout).add(id_)
    require(development and heldout, 'Both development and held-out reference sets are required')
    require(set(preds) == heldout, 'Predictions must cover exactly every held-out ID (including abstentions)')
    matrix = {ref: {pred: 0 for pred in CLASSES} for ref in CLASSES}
    covered = correct = covered_correct = worthy = falsely_excluded = worthy_recommended = unworthy = unnecessary_recommendations = 0
    actions = Counter()
    exclusions = 0
    for id_ in sorted(heldout):
        ref, pred = refs[id_], preds[id_]
        label, action = pred.get('label'), pred.get('ocr_action')
        require(label in CLASSES, f'Invalid predicted label: {id_}')
        require(action in ACTIONS, f'Invalid OCR action: {id_}')
        matrix[ref['label']][label] += 1
        # UNKNOWN is a genuine reference label, but an unknown prediction never
        # counts as a correct autonomous classification. Track matching unknown separately.
        match = label == ref['label']
        if label != UNKNOWN:
            covered += 1
            covered_correct += int(match)
        correct += int(match and label != UNKNOWN)
        actions[action] += 1
        exclusions += int(action == 'exclude')
        if ref['ocr_worthy']:
            worthy += 1
            falsely_excluded += int(action == 'exclude')
            worthy_recommended += int(action == 'recommend')
        else:
            unworthy += 1
            unnecessary_recommendations += int(action == 'recommend')
    per_class = {}
    for label in CLASSES:
        tp = matrix[label][label]
        support = sum(matrix[label].values())
        predicted = sum(row[label] for row in matrix.values())
        per_class[label] = {'support': support, 'predicted': predicted,
                            'precision': metric(tp, predicted), 'recall': metric(tp, support)}
    strict = metric(correct, len(heldout))
    recall = metric(worthy - falsely_excluded, worthy)
    # Require a lower confidence bound >=99%, not just a perfect small sample.
    # Every known class needs representation and reliable precision before an
    # autonomous tag decision is considered. UNKNOWN never drives automation.
    def meets(m):
        return m['wilson_95'] is not None and m['wilson_95'][0] >= .99
    all_known_supported = all(per_class[label]['support'] > 0 for label in CLASSES[:-1])
    numeric_tag_gate = meets(strict) and all_known_supported and all(meets(per_class[label]['precision']) for label in CLASSES[:-1])
    report = {'schema': 1, 'model_fingerprint': model,
            'development_items': len(development), 'heldout_items': len(heldout),
            'heldout_groups': len({refs[i]['group'] for i in heldout}),
            'strict_accuracy_abstentions_count_as_errors': strict,
            'coverage': metric(covered, len(heldout)), 'covered_accuracy': metric(covered_correct, covered),
            'abstentions': len(heldout) - covered, 'unknown_reference_predicted_unknown': matrix[UNKNOWN][UNKNOWN],
            'confusion_matrix': matrix, 'per_class': per_class,
            'ocr_actions': dict(actions), 'ocr_worthy_not_excluded': recall,
            'ocr_worthy_recommended': metric(worthy_recommended, worthy),
            'false_exclusion_rate': metric(falsely_excluded, worthy),
            'unnecessary_recommendation_rate': metric(unnecessary_recommendations, unworthy),
            'numeric_tag_gate': numeric_tag_gate,
            'numeric_exclusion_gate': numeric_tag_gate and meets(recall) and exclusions > 0,
            'automation_authorized': False,
            'limitations': ['Wilson intervals assume independent items; recording groups may be correlated.',
                            'Manual corpus quality, representativeness, thresholds and approval must be verified independently.',
                            'Numeric results never enable automatic selection or exclusion.']}
    if any('primary_category' in row or 'tags' in row for row in (*refs.values(), *preds.values())):
        report['categories_and_tags'] = evaluate_categories_and_tags(refs, preds, heldout)
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('reference', type=Path)
    parser.add_argument('predictions', type=Path)
    args = parser.parse_args()
    try:
        result = evaluate(json.loads(args.reference.read_text()), json.loads(args.predictions.read_text()))
    except (ValueError, TypeError, OSError, AttributeError) as error:
        parser.exit(2, f'Invalid evaluation: {error}\n')
    print(json.dumps(result, indent=2, allow_nan=False))


if __name__ == '__main__':
    main()
