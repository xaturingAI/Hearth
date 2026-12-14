//! Decoding sound files (MP3, Ogg Vorbis, WAV via symphonia) to Hearth's
//! mix format: interleaved stereo f32 at [`RATE`].

use std::collections::VecDeque;
use std::path::PathBuf;
use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::errors::Error;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, TrackType};
use symphonia::core::io::{MediaSource, MediaSourceStream};
use symphonia::core::meta::MetadataOptions;

/// The mix rate (the theme music's own rate, so it is not resampled).
pub const RATE: u32 = 44100;

/// Where a sound comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    File(PathBuf),
    /// Built into Hearth (the default theme): bytes and a file name.
    Static(&'static [u8], &'static str),
}

impl Source {
    /// A name for people: the file name without extension, dashes as spaces.
    pub fn title(&self) -> String {
        let name = match self {
            Source::File(p) => p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
            Source::Static(_, n) => n.rsplit_once('.').map_or(*n, |(s, _)| s).rsplit('/').next().unwrap_or("").to_owned(),
        };
        name.replace(['-', '_'], " ")
    }

    fn ext(&self) -> Option<String> {
        match self {
            Source::File(p) => p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()),
            Source::Static(_, n) => n.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()),
        }
    }

    fn open(&self) -> std::io::Result<Box<dyn MediaSource>> {
        Ok(match self {
            Source::File(p) => Box::new(std::fs::File::open(p)?),
            Source::Static(b, _) => Box::new(std::io::Cursor::new(*b)),
        })
    }
}

/// A decoder that hands out stereo frames at [`RATE`], a packet at a time.
pub struct Stream {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track: u32,
    rate: u32,
    channels: usize,
    /// Decoded stereo frames at the file's rate, not handed out yet.
    pending: VecDeque<[f32; 2]>,
    /// Resampling: position between `prev` and the next pending frame.
    frac: f64,
    prev: [f32; 2],
    scratch: Vec<f32>,
    done: bool,
}

impl Stream {
    pub fn open(src: &Source) -> Result<Stream, String> {
        let mss = MediaSourceStream::new(src.open().map_err(|e| e.to_string())?, Default::default());
        let mut hint = Hint::new();
        if let Some(e) = src.ext() {
            hint.with_extension(&e);
        }
        let format = symphonia::default::get_probe().probe(&hint, mss, FormatOptions::default(), MetadataOptions::default()).map_err(|e| format!("{}: {e}", src.title()))?;
        let track = format.default_track(TrackType::Audio).ok_or_else(|| format!("{}: no sound in it", src.title()))?;
        let params = track.codec_params.as_ref().and_then(|p| p.audio()).ok_or_else(|| format!("{}: not audio", src.title()))?;
        let decoder = symphonia::default::get_codecs().make_audio_decoder(params, &AudioDecoderOptions::default()).map_err(|e| format!("{}: {e}", src.title()))?;
        let track_id = track.id;
        let rate = params.sample_rate.unwrap_or(RATE);
        Ok(Stream { format, decoder, track: track_id, rate, channels: 0, pending: VecDeque::new(), frac: 0.0, prev: [0.0; 2], scratch: Vec::new(), done: false })
    }

    /// Decodes one more packet into `pending`. False at the end.
    fn more(&mut self) -> bool {
        loop {
            let packet = match self.format.next_packet() {
                Ok(Some(p)) => p,
                Ok(None) => return false,
                Err(Error::IoError(_)) => return false,
                Err(e) => {
                    tracing::debug!("audio: {e}");
                    return false;
                }
            };
            if packet.track_id != self.track {
                continue;
            }
            match self.decoder.decode(&packet) {
                Ok(buf) => {
                    let ch = buf.spec().channels().count().max(1);
                    self.channels = ch;
                    self.rate = buf.spec().rate();
                    self.scratch.resize(buf.samples_interleaved(), 0.0);
                    buf.copy_to_slice_interleaved(&mut self.scratch);
                    for f in self.scratch.chunks_exact(ch) {
                        let st = if ch == 1 { [f[0], f[0]] } else { [f[0], f[1]] };
                        self.pending.push_back(st);
                    }
                    return true;
                }
                Err(Error::DecodeError(_)) => continue,
                Err(_) => return false,
            }
        }
    }

    /// Fills `out` (interleaved stereo); returns frames written (fewer only
    /// at the end of the file).
    pub fn fill(&mut self, out: &mut [f32]) -> usize {
        let want = out.len() / 2;
        let mut n = 0;
        while n < want {
            if self.pending.is_empty() && (self.done || !self.more()) {
                self.done = true;
                break;
            }
            if self.rate == RATE {
                let f = self.pending.pop_front().unwrap_or_default();
                out[2 * n] = f[0];
                out[2 * n + 1] = f[1];
                n += 1;
                continue;
            }
            // Linear resampling from the file's rate.
            let step = self.rate as f64 / RATE as f64;
            while self.frac >= 1.0 {
                match self.pending.pop_front() {
                    Some(f) => self.prev = f,
                    None => break,
                }
                self.frac -= 1.0;
            }
            let Some(next) = self.pending.front().copied() else { continue };
            let t = self.frac as f32;
            out[2 * n] = self.prev[0] + (next[0] - self.prev[0]) * t;
            out[2 * n + 1] = self.prev[1] + (next[1] - self.prev[1]) * t;
            self.frac += step;
            n += 1;
        }
        n
    }
}

/// A whole (short) sound as stereo at [`RATE`].
pub fn decode_all(src: &Source) -> Result<Vec<f32>, String> {
    let mut s = Stream::open(src)?;
    let mut out = Vec::new();
    let mut buf = vec![0.0f32; 4096];
    loop {
        let n = s.fill(&mut buf);
        out.extend_from_slice(&buf[..2 * n]);
        if n < buf.len() / 2 {
            break;
        }
        if out.len() > RATE as usize * 2 * 10 {
            return Err(format!("{}: longer than 10 s; interface sounds are short", src.title()));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav(rate: u32, ch: u16, samples: &[i16]) -> Vec<u8> {
        let data: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        let mut v = Vec::new();
        v.extend_from_slice(b"RIFF");
        v.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        v.extend_from_slice(b"WAVEfmt ");
        v.extend_from_slice(&16u32.to_le_bytes());
        v.extend_from_slice(&1u16.to_le_bytes());
        v.extend_from_slice(&ch.to_le_bytes());
        v.extend_from_slice(&rate.to_le_bytes());
        v.extend_from_slice(&(rate * ch as u32 * 2).to_le_bytes());
        v.extend_from_slice(&(ch * 2).to_le_bytes());
        v.extend_from_slice(&16u16.to_le_bytes());
        v.extend_from_slice(b"data");
        v.extend_from_slice(&(data.len() as u32).to_le_bytes());
        v.extend_from_slice(&data);
        v
    }

    #[test]
    fn mono_wav_becomes_stereo_and_other_rates_are_resampled() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.wav");
        std::fs::write(&p, wav(RATE, 1, &[16384; 441])).unwrap();
        let s = decode_all(&Source::File(p)).unwrap();
        assert_eq!(s.len(), 882);
        assert!((s[0] - 0.5).abs() < 0.01 && (s[1] - 0.5).abs() < 0.01);
        let p = dir.path().join("b.wav");
        std::fs::write(&p, wav(22050, 2, &[8192; 2 * 2205])).unwrap();
        let s = decode_all(&Source::File(p)).unwrap();
        let frames = s.len() / 2;
        assert!((4405..=4411).contains(&frames), "{frames} frames for 0.1 s");
    }

    /// The sound packs and music in the repo all decode.
    #[test]
    fn theme_files_decode() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../themes");
        for theme in ["default", "winter-ice", "cherry-blossom"] {
            for s in crate::Sfx::ALL {
                let p = root.join(theme).join("sounds").join(format!("{}.wav", s.name()));
                let v = decode_all(&Source::File(p.clone())).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
                assert!(v.len() > 100, "{}", p.display());
            }
        }
        let mp3 = root.join("default/Morning-Light/Morning-Light.mp3");
        let mut s = Stream::open(&Source::File(mp3)).unwrap();
        let mut buf = vec![0.0f32; 20 * RATE as usize];
        assert_eq!(s.fill(&mut buf), 10 * RATE as usize, "ten seconds of music");
        assert!(buf.iter().any(|v| v.abs() > 0.02), "and it is not silence (its quiet intro peaks at -27 dB)");
        assert_eq!(Source::File("x/Ice-Road-Sunrise.mp3".into()).title(), "Ice Road Sunrise");
    }
}
