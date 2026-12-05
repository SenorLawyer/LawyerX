//! Resources build.rs embeds compressed, unpacked when first needed.

use std::sync::OnceLock;

fn inflate(data: &[u8]) -> Vec<u8> {
    miniz_oxide::inflate::decompress_to_vec(data).expect("build.rs deflated it")
}

/// ShareX's emoji catalog (Assets/emoji-catalog.json, 482 KB as 36 KB).
pub fn emoji_catalog() -> String {
    String::from_utf8(inflate(include_bytes!(concat!(env!("OUT_DIR"), "/emoji-catalog.json.deflate")))).expect("the catalog is UTF-8")
}

/// ShareX's notification sounds, as WAV files.
#[derive(Clone, Copy)]
pub enum Wav {
    Capture,
    TaskCompleted,
    ActionCompleted,
    Error,
}

/// The sound's WAV file, unpacked the first time it is played and kept (PlaySound reads it
/// while it plays).
pub fn wav(which: Wav) -> &'static [u8] {
    static WAVS: [OnceLock<Vec<u8>>; 4] = [const { OnceLock::new() }; 4];
    let packed: &[u8] = match which {
        Wav::Capture => include_bytes!(concat!(env!("OUT_DIR"), "/CaptureSound.wav.packed")),
        Wav::TaskCompleted => include_bytes!(concat!(env!("OUT_DIR"), "/TaskCompletedSound.wav.packed")),
        Wav::ActionCompleted => include_bytes!(concat!(env!("OUT_DIR"), "/ActionCompletedSound.wav.packed")),
        Wav::Error => include_bytes!(concat!(env!("OUT_DIR"), "/ErrorSound.wav.packed")),
    };
    WAVS[which as usize].get_or_init(|| unpack(packed))
}

/// build.rs's `pack_wav` undone: the WAV file exactly as it was.
fn unpack(packed: &[u8]) -> Vec<u8> {
    let word = |i: usize| u32::from_le_bytes(packed[i * 4..i * 4 + 4].try_into().unwrap()) as usize;
    let (head, tail, channels, frames) = (word(0), word(1), word(2), word(3));
    let raw = inflate(&packed[16..]);
    let body = &raw[head + tail..];
    let mut samples = vec![0i32; frames * channels];
    for c in 0..channels {
        let planes = &body[c * 3 * frames..(c + 1) * 3 * frames];
        for i in 0..frames {
            let z = planes[i] as u32 | (planes[frames + i] as u32) << 8 | (planes[2 * frames + i] as u32) << 16;
            let e = (z >> 1) as i32 ^ -((z & 1) as i32);
            let guess = match i {
                0 => 0,
                1 => samples[c],
                _ => 2 * samples[(i - 1) * channels + c] - samples[(i - 2) * channels + c],
            };
            samples[i * channels + c] = guess + e;
        }
    }
    let mut wav = Vec::with_capacity(head + samples.len() * 2 + tail);
    wav.extend_from_slice(&raw[..head]);
    for s in samples {
        wav.extend_from_slice(&(s as i16).to_le_bytes());
    }
    wav.extend_from_slice(&raw[head..head + tail]);
    wav
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sounds_unpack_to_the_original_files() {
        let originals: [(Wav, &[u8]); 4] = [
            (Wav::Capture, include_bytes!("../res/sounds/CaptureSound.wav")),
            (Wav::TaskCompleted, include_bytes!("../res/sounds/TaskCompletedSound.wav")),
            (Wav::ActionCompleted, include_bytes!("../res/sounds/ActionCompletedSound.wav")),
            (Wav::Error, include_bytes!("../res/sounds/ErrorSound.wav")),
        ];
        for (w, original) in originals {
            assert!(wav(w) == original, "a sound changed in packing");
        }
    }

    #[test]
    fn the_emoji_catalog_unpacks_to_the_original() {
        assert_eq!(emoji_catalog(), include_str!("../res/emoji-catalog.json"));
    }
}
