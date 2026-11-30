//! Validate the WAV container itself, not merely ffprobe's inferred duration.
use anyhow::{ensure, Context, Result};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
};
fn u32le(b: &[u8]) -> u32 {
    u32::from_le_bytes(b.try_into().unwrap())
}
fn u64le(b: &[u8]) -> u64 {
    u64::from_le_bytes(b.try_into().unwrap())
}
pub fn samples(path: &Path) -> Result<u64> {
    let mut f = File::open(path)?;
    let size = f.metadata()?.len();
    let mut h = [0u8; 12];
    f.read_exact(&mut h)?;
    let rf64 = &h[..4] == b"RF64";
    ensure!(
        (rf64 || &h[..4] == b"RIFF") && &h[8..12] == b"WAVE",
        "Not a RIFF/RF64 WAVE file"
    );
    if !rf64 {
        ensure!(
            u64::from(u32le(&h[4..8])) + 8 == size,
            "RIFF declared length differs from physical file length"
        );
    }
    if rf64 {
        ensure!(
            u32le(&h[4..8]) == u32::MAX,
            "RF64 requires RIFF length sentinel"
        );
    }
    let mut ds_samples = None;
    let mut ds_data = None;
    let mut fmt = false;
    let mut data = None;
    let mut pos = 12u64;
    let mut chunks = 0;
    while pos < size {
        chunks += 1;
        ensure!(chunks <= 100000 && size - pos >= 8, "Malformed WAV chunks");
        f.seek(SeekFrom::Start(pos))?;
        let mut c = [0u8; 8];
        f.read_exact(&mut c)?;
        let raw = u32le(&c[4..]);
        let n = if rf64 && &c[..4] == b"data" && raw == u32::MAX {
            ds_data.context("RF64 missing ds64 data size")?
        } else {
            u64::from(raw)
        };
        let next = pos
            .checked_add(8)
            .and_then(|x| x.checked_add(n))
            .and_then(|x| x.checked_add(n % 2))
            .context("WAV chunk size overflow")?;
        ensure!(
            next <= size,
            "WAV chunk extends beyond physical file (truncated or corrupt)"
        );
        match &c[..4] {
            b"ds64" => {
                ensure!(
                    rf64 && pos == 12 && n >= 28 && ds_data.is_none(),
                    "Invalid RF64 ds64"
                );
                let mut d = [0u8; 28];
                f.read_exact(&mut d)?;
                ensure!(
                    u64le(&d[..8]).checked_add(8) == Some(size),
                    "RF64 declared length differs from physical file length"
                );
                ds_data = Some(u64le(&d[8..16]));
                ds_samples = Some(u64le(&d[16..24]));
            }
            b"fmt " => {
                ensure!(!fmt && n >= 16, "Invalid WAV fmt chunk");
                let mut d = [0u8; 16];
                f.read_exact(&mut d)?;
                ensure!(
                    u16::from_le_bytes(d[..2].try_into().unwrap()) == 1
                        && u16::from_le_bytes(d[2..4].try_into().unwrap()) == 1
                        && u32le(&d[4..8]) == 16000
                        && u32le(&d[8..12]) == 32000
                        && u16::from_le_bytes(d[12..14].try_into().unwrap()) == 2
                        && u16::from_le_bytes(d[14..16].try_into().unwrap()) == 16,
                    "WAV format must be mono 16-bit PCM at 16 kHz"
                );
                fmt = true;
            }
            b"data" => {
                ensure!(
                    fmt && data.is_none() && n > 0 && n % 2 == 0,
                    "Missing format or invalid PCM data chunk"
                );
                data = Some(n / 2);
            }
            _ => {}
        }
        pos = next;
    }
    ensure!(!rf64 || ds_data.is_some(), "RF64 missing ds64");
    let samples = data.context("WAV contains no PCM samples")?;
    if rf64 {
        ensure!(
            ds_data == samples.checked_mul(2) && ds_samples == Some(samples),
            "RF64 data size or sample count mismatch"
        );
    }
    Ok(samples)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fixture() {
        assert_eq!(samples(Path::new("fixtures/silence.wav")).unwrap(), 32000);
    }
}
#[cfg(test)]
mod corrupt_tests {
    use super::*;
    #[test]
    fn truncated_file_preserved() {
        let mut b = std::fs::read("fixtures/silence.wav").unwrap();
        b.truncate(b.len() - 2);
        let p = std::env::temp_dir().join(format!("organizer-corrupt-{}.wav", crate::safety::id()));
        crate::safety::write_new(&p, &b).unwrap();
        assert!(samples(&p).is_err());
        assert_eq!(std::fs::read(&p).unwrap(), b);
    }
}

#[cfg(test)]
mod rf64_tests {
    use super::*;
    fn fixture(samples: u64, sentinel: u32) -> Vec<u8> {
        let original = std::fs::read("fixtures/silence.wav").unwrap();
        let mut b = Vec::new();
        b.extend_from_slice(b"RF64");
        b.extend_from_slice(&sentinel.to_le_bytes());
        b.extend_from_slice(b"WAVEds64");
        b.extend_from_slice(&28u32.to_le_bytes());
        b.extend_from_slice(&(original.len() as u64 + 36 - 8).to_le_bytes());
        b.extend_from_slice(&64000u64.to_le_bytes());
        b.extend_from_slice(&samples.to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes());
        b.extend_from_slice(&original[12..]);
        let data = b.windows(4).position(|v| v == b"data").unwrap();
        b[data + 4..data + 8].copy_from_slice(&u32::MAX.to_le_bytes());
        b
    }
    #[test]
    fn validates_rf64_sample_count_and_sentinel() {
        for (count, sentinel, valid) in [
            (32000, u32::MAX, true),
            (32001, u32::MAX, false),
            (32000, 0, false),
        ] {
            let b = fixture(count, sentinel);
            let p =
                std::env::temp_dir().join(format!("organizer-rf64-{}.wav", crate::safety::id()));
            crate::safety::write_new(&p, &b).unwrap();
            assert_eq!(
                samples(&p).is_ok(),
                valid,
                "count={count}, sentinel={sentinel}"
            );
            assert_eq!(std::fs::read(&p).unwrap(), b);
        }
    }
}
