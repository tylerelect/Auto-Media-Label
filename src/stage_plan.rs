//! Pure stage planning shared by execution and preview. No I/O.
use crate::pipeline::Stage;

pub fn needs_wav(stages: &[Stage], sound: bool) -> bool {
    !stages.contains(&Stage::Audio) && (stages.contains(&Stage::Transcript)
        || (sound && stages.contains(&Stage::Classification)))
}

pub fn resolve(mut stages: Vec<Stage>, include_wav: bool, sound: bool) -> Vec<Stage> {
    if include_wav && needs_wav(&stages, sound) { stages.insert(0, Stage::Audio); }
    stages
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_stage_combinations() {
        for mask in 0..32 {
            let stages = crate::selected_stages(std::array::from_fn(|i| mask & (1 << i) != 0));
            for sound in [false, true] {
                assert_eq!(resolve(stages.clone(), false, sound), stages);
                let plan = resolve(stages.clone(), true, sound);
                assert_eq!(plan.len(), stages.len() + usize::from(needs_wav(&stages, sound)));
                if plan.contains(&Stage::Transcript) { assert_eq!(plan.first(), Some(&Stage::Audio)); }
                assert_eq!(resolve(plan.clone(), true, sound), plan);
            }
        }
    }
}
