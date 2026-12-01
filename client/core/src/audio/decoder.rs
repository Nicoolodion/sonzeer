//! Symphonia decoder: FLAC/MP3/OGG→interleaved f32.
//!
//! Decoding runs on its own thread; this type is not `Send`-bound by design and
//! the caller owns it from the decode thread.

use std::fs::File;
use std::path::Path;

use symphonia::core::audio::{AudioBufferRef, Signal};
use symphonia::core::codecs::{Decoder, DecoderOptions};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo};
use symphonia::core::io::{MediaSource, MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use symphonia::core::units::Time;

#[derive(Debug, thiserror::Error)]
pub enum DecodeError {
    #[error("unsupported or corrupt audio: {0}")]
    Open(String),
    #[error("decoder failed: {0}")]
    Decode(String),
    #[error("seek failed: {0}")]
    Seek(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioFormatInfo {
    pub sample_rate: u32,
    pub channels: usize,
}

pub struct AudioDecoder {
    reader: Box<dyn FormatReader>,
    decoder: Box<dyn Decoder>,
    track_id: u32,
    info: AudioFormatInfo,
    eof: bool,
    /// Scratch buffer reused for every packet.
    samples: Vec<f32>,
    packets_decoded: u64,
}

impl AudioDecoder {
    pub fn open(source: Box<dyn MediaSource>) -> Result<Self, DecodeError> {
        let stream = MediaSourceStream::new(source, MediaSourceStreamOptions::default());
        Self::from_stream(stream)
    }

    pub fn open_file(path: &Path) -> Result<Self, DecodeError> {
        let file = File::open(path).map_err(|e| DecodeError::Open(e.to_string()))?;
        let stream = MediaSourceStream::new(Box::new(file), MediaSourceStreamOptions::default());
        let mut hint = Hint::new();
        if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            hint.with_extension(ext);
        }
        Self::from_stream_with_hint(stream, hint)
    }

    fn from_stream(stream: MediaSourceStream) -> Result<Self, DecodeError> {
        Self::from_stream_with_hint(stream, Hint::new())
    }

    fn from_stream_with_hint(stream: MediaSourceStream, hint: Hint) -> Result<Self, DecodeError> {
        let probed = symphonia::default::get_probe()
            .format(
                &hint,
                stream,
                &FormatOptions {
                    enable_gapless: true,
                    ..Default::default()
                },
                &MetadataOptions::default(),
            )
            .map_err(|e| DecodeError::Open(e.to_string()))?;
        let reader = probed.format;
        let track = reader
            .default_track()
            .ok_or_else(|| DecodeError::Open("no default audio track".to_string()))?;
        let track_id = track.id;
        let params = &track.codec_params;
        let sample_rate = params
            .sample_rate
            .ok_or_else(|| DecodeError::Open("unknown sample rate".to_string()))?;
        let channels = params
            .channels
            .map(|c| c.count())
            .ok_or_else(|| DecodeError::Open("unknown channel count".to_string()))?;
        let decoder = symphonia::default::get_codecs()
            .make(params, &DecoderOptions::default())
            .map_err(|e| DecodeError::Open(e.to_string()))?;
        Ok(Self {
            reader,
            decoder,
            track_id,
            info: AudioFormatInfo {
                sample_rate,
                channels,
            },
            eof: false,
            samples: Vec::new(),
            packets_decoded: 0,
        })
    }

    pub fn info(&self) -> AudioFormatInfo {
        self.info
    }

    pub fn packets_decoded(&self) -> u64 {
        self.packets_decoded
    }

    /// Decode the next packet into interleaved f32. `None` means end of stream.
    pub fn decode_next(&mut self) -> Result<Option<&[f32]>, DecodeError> {
        if self.eof {
            return Ok(None);
        }
        loop {
            let packet = match self.reader.next_packet() {
                Ok(packet) => packet,
                Err(SymphoniaError::IoError(e))
                    if e.kind() == std::io::ErrorKind::UnexpectedEof =>
                {
                    self.eof = true;
                    return Ok(None);
                }
                Err(SymphoniaError::ResetRequired) => {
                    // Stream changed (chained OGG); keep the same decoder.
                    continue;
                }
                Err(e) => return Err(DecodeError::Decode(e.to_string())),
            };
            if packet.track_id() != self.track_id {
                continue;
            }
            let decoded = match self.decoder.decode(&packet) {
                Ok(decoded) => decoded,
                Err(SymphoniaError::DecodeError(_)) => continue,
                Err(e) => return Err(DecodeError::Decode(e.to_string())),
            };
            self.packets_decoded += 1;
            self.samples.clear();
            append_interleaved(&decoded, &mut self.samples);
            return Ok(Some(&self.samples));
        }
    }

    /// Seek to `position_ms`. Symphonia seeks to the nearest packet before the
    /// target; the engine trims the leftover samples.
    pub fn seek(&mut self, position_ms: u64) -> Result<(), DecodeError> {
        let time = Time::new(position_ms / 1000, (position_ms % 1000) as f64 / 1000.0);
        self.reader
            .seek(
                SeekMode::Accurate,
                SeekTo::Time {
                    time,
                    track_id: Some(self.track_id),
                },
            )
            .map_err(|e| DecodeError::Seek(e.to_string()))?;
        self.eof = false;
        Ok(())
    }
}

fn append_interleaved(buffer: &AudioBufferRef, out: &mut Vec<f32>) {
    match buffer {
        AudioBufferRef::F32(buf) => {
            let frames = buf.frames();
            let channels = buf.spec().channels.count();
            out.reserve(frames * channels);
            for frame in 0..frames {
                for channel in 0..channels {
                    out.push(buf.chan(channel)[frame]);
                }
            }
        }
        AudioBufferRef::S16(buf) => {
            let frames = buf.frames();
            let channels = buf.spec().channels.count();
            out.reserve(frames * channels);
            for frame in 0..frames {
                for channel in 0..channels {
                    out.push(buf.chan(channel)[frame] as f32 / 32768.0);
                }
            }
        }
        AudioBufferRef::S24(buf) => {
            let frames = buf.frames();
            let channels = buf.spec().channels.count();
            out.reserve(frames * channels);
            for frame in 0..frames {
                for channel in 0..channels {
                    out.push(buf.chan(channel)[frame].inner() as f32 / 8_388_608.0);
                }
            }
        }
        AudioBufferRef::S32(buf) => {
            let frames = buf.frames();
            let channels = buf.spec().channels.count();
            out.reserve(frames * channels);
            for frame in 0..frames {
                for channel in 0..channels {
                    out.push(buf.chan(channel)[frame] as f32 / 2_147_483_648.0);
                }
            }
        }
        AudioBufferRef::U8(buf) => {
            let frames = buf.frames();
            let channels = buf.spec().channels.count();
            out.reserve(frames * channels);
            for frame in 0..frames {
                for channel in 0..channels {
                    out.push((buf.chan(channel)[frame] as f32 - 128.0) / 128.0);
                }
            }
        }
        other => {
            // Convert uncommon formats through Symphonia's sample buffer.
            let spec = *other.spec();
            let mut converted =
                symphonia::core::audio::AudioBuffer::<f32>::new(other.capacity() as u64, spec);
            other.convert(&mut converted);
            let frames = converted.frames();
            let channels = spec.channels.count();
            out.reserve(frames * channels);
            for frame in 0..frames {
                for channel in 0..channels {
                    out.push(converted.chan(channel)[frame]);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[derive(Debug)]
    struct MemorySource {
        cursor: Cursor<Vec<u8>>,
    }

    impl MediaSource for MemorySource {
        fn is_seekable(&self) -> bool {
            true
        }
        fn byte_len(&self) -> Option<u64> {
            Some(self.cursor.get_ref().len() as u64)
        }
    }

    impl std::io::Read for MemorySource {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            std::io::Read::read(&mut self.cursor, buf)
        }
    }

    impl std::io::Seek for MemorySource {
        fn seek(&mut self, pos: std::io::SeekFrom) -> std::io::Result<u64> {
            std::io::Seek::seek(&mut self.cursor, pos)
        }
    }

    fn fixture() -> Option<Vec<u8>> {
        // The repo keeps the PoC's fixtures; tests skip cleanly elsewhere.
        let path = std::path::Path::new(
            "../../flac-server-depricated/data/downloads/Adamant/04 - Schwarz.flac",
        );
        std::fs::read(path).ok()
    }

    #[test]
    fn decodes_a_real_flac_when_available() {
        let Some(bytes) = fixture() else {
            eprintln!("fixture not present; skipping");
            return;
        };
        let source = MemorySource {
            cursor: Cursor::new(bytes),
        };
        let mut decoder = AudioDecoder::open(Box::new(source)).unwrap();
        let info = decoder.info();
        assert!(info.sample_rate >= 44_100);
        assert!(info.channels >= 1);
        let samples = decoder.decode_next().unwrap().expect("first packet");
        assert!(!samples.is_empty());
        assert!(samples.iter().all(|s| s.is_finite()));

        decoder.seek(1_000).unwrap();
        let mut decoded = 0usize;
        while let Some(frame) = decoder.decode_next().unwrap() {
            decoded += frame.len();
            if decoded > 10_000 {
                break;
            }
        }
        assert!(decoded > 0);
    }
}
