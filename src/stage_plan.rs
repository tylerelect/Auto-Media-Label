//! Pure stage planning shared by execution and preview. No I/O.
use crate::pipeline::Stage;

pub fn automatic(c: &crate::config::Config) -> Vec<Stage> {
    [
        (c.auto_audio, Stage::Audio),
        (c.auto_transcribe, Stage::Transcript),
        (c.auto_vision, Stage::Vision),
        (c.auto_classify, Stage::Classification),
        (c.auto_ocr, Stage::Ocr),
    ]
    .into_iter()
    .filter_map(|(enabled, stage)| enabled.then_some(stage))
    .collect()
}

pub fn needs_wav(stages: &[Stage], sound: bool) -> bool {
    !stages.contains(&Stage::Audio)
        && (stages.contains(&Stage::Transcript)
            || (sound && stages.contains(&Stage::Classification)))
}

pub fn canonicalize(stages: &mut [Stage]) {
    stages.sort_by_key(|stage| match stage {
        Stage::Audio => 0,
        Stage::Transcript => 1,
        Stage::Vision => 2,
        Stage::Classification => 3,
        Stage::Ocr => 4,
    });
}

pub fn resolve(mut stages: Vec<Stage>, include_wav: bool, sound: bool) -> Vec<Stage> {
    if include_wav && needs_wav(&stages, sound) {
        stages.insert(0, Stage::Audio);
    }
    canonicalize(&mut stages);
    stages
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn automatic_vision_and_ocr_are_independent() {
        let mut c = crate::config::Config::default();
        c.auto_vision = true;
        assert_eq!(automatic(&c), vec![Stage::Vision]);
        c.auto_vision = false;
        c.auto_ocr = true;
        assert_eq!(automatic(&c), vec![Stage::Ocr]);
        let roundtrip: crate::config::Config =
            toml::from_str(&toml::to_string(&c).unwrap()).unwrap();
        assert_eq!(automatic(&roundtrip), vec![Stage::Ocr]);
    }
    #[test]
    fn still_images_use_metadata_and_ocr_for_all_stage_combinations() {
        for mask in 0..32 {
            let stages = crate::selected_stages(std::array::from_fn(|i| mask & (1 << i) != 0));
            let applicable: Vec<_> = resolve(stages.clone(), true, true)
                .into_iter()
                .filter(|s| s.applies_to(crate::webdav::MediaKind::StillImage))
                .collect();
            assert_eq!(
                applicable,
                [Stage::Classification, Stage::Ocr]
                    .into_iter()
                    .filter(|stage| stages.contains(stage))
                    .collect::<Vec<_>>()
            );
        }
    }
    #[test]
    fn all_stage_combinations() {
        for mask in 0..32 {
            let stages = crate::selected_stages(std::array::from_fn(|i| mask & (1 << i) != 0));
            for sound in [false, true] {
                assert_eq!(resolve(stages.clone(), false, sound), stages);
                let plan = resolve(stages.clone(), true, sound);
                assert_eq!(
                    plan.len(),
                    stages.len() + usize::from(needs_wav(&stages, sound))
                );
                if plan.contains(&Stage::Transcript) {
                    assert_eq!(plan.first(), Some(&Stage::Audio));
                }
                assert_eq!(resolve(plan.clone(), true, sound), plan);
            }
        }
    }
}
