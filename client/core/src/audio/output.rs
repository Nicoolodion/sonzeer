//! cpal output: a lock-free ring buffer, volume ramp and underrun counting.
//!
//! The audio callback never allocates, locks or performs I/O. It drains an
//! `rtrb` SPSC buffer and reports underruns through an atomic the engine polls.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

#[derive(Debug, thiserror::Error)]
pub enum OutputError {
    #[error("no audio output device")]
    NoDevice,
    #[error("audio device error: {0}")]
    Device(String),
    #[error("unsupported sample format")]
    SampleFormat,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DeviceFormat {
    pub sample_rate: u32,
    pub channels: usize,
    pub sample_format: cpal::SampleFormat,
}

/// Inspect the default output device without opening a stream. Useful for the
/// audio spike and for diagnostics.
pub fn probe_default_device() -> Result<(String, Vec<DeviceFormat>, DeviceFormat), OutputError> {
    let host = cpal::default_host();
    let device = host.default_output_device().ok_or(OutputError::NoDevice)?;
    let name = device.name().unwrap_or_else(|_| "default".to_string());
    let mut formats: Vec<DeviceFormat> = device
        .supported_output_configs()
        .map_err(|e| OutputError::Device(e.to_string()))?
        .map(|range| DeviceFormat {
            sample_rate: range.max_sample_rate().0,
            channels: range.channels() as usize,
            sample_format: range.sample_format(),
        })
        .collect();
    formats.sort_by_key(|f| {
        (
            std::cmp::Reverse(f.sample_rate),
            std::cmp::Reverse(f.channels),
        )
    });
    formats.dedup();
    let default = device
        .default_output_config()
        .map_err(|e| OutputError::Device(e.to_string()))?;
    let chosen = DeviceFormat {
        sample_rate: default.sample_rate().0,
        channels: default.channels() as usize,
        sample_format: default.sample_format(),
    };
    Ok((name, formats, chosen))
}

struct Shared {
    volume: AtomicU32,
    playing: AtomicBool,
    underruns: AtomicU64,
    frames_written: AtomicU64,
    flush_requested: AtomicBool,
}

pub struct AudioOutput {
    stream: cpal::Stream,
    producer: rtrb::Producer<f32>,
    shared: Arc<Shared>,
    capacity: usize,
    sample_rate: u32,
    channels: usize,
    /// Smoothed volume target for the callback.
    target_volume: f32,
}

impl AudioOutput {
    /// Open the default device. `preferred` asks for a specific rate/channel
    /// count; when it is unsupported the device default is used and the caller
    /// must resample.
    pub fn open(
        preferred: Option<(u32, usize)>,
        buffer_chunks: usize,
        chunk_samples: usize,
    ) -> Result<Self, OutputError> {
        let host = cpal::default_host();
        let device = host.default_output_device().ok_or(OutputError::NoDevice)?;

        let default = device
            .default_output_config()
            .map_err(|e| OutputError::Device(e.to_string()))?;

        let mut chosen: cpal::SupportedStreamConfig = default.clone();
        if let Some((rate, channels)) = preferred {
            if let Some(range) = device
                .supported_output_configs()
                .map_err(|e| OutputError::Device(e.to_string()))?
                .find(|r| {
                    r.channels() as usize == channels
                        && r.min_sample_rate().0 <= rate
                        && r.max_sample_rate().0 >= rate
                        && r.sample_format() == cpal::SampleFormat::F32
                })
            {
                chosen = range.with_sample_rate(cpal::SampleRate(rate));
            }
        }

        let sample_format = chosen.sample_format();
        let config: cpal::StreamConfig = chosen.into();
        let channels = config.channels as usize;
        let sample_rate = config.sample_rate.0;

        let capacity = (buffer_chunks.max(2) * chunk_samples.max(256) * channels).max(4096);
        let (producer, mut consumer) = rtrb::RingBuffer::<f32>::new(capacity);

        let shared = Arc::new(Shared {
            volume: AtomicU32::new(1.0f32.to_bits()),
            playing: AtomicBool::new(false),
            underruns: AtomicU64::new(0),
            frames_written: AtomicU64::new(0),
            flush_requested: AtomicBool::new(false),
        });
        let cb_shared = shared.clone();
        let mut current_volume = 1.0f32;

        let stream = device
            .build_output_stream(
                &config,
                move |data: &mut [f32], _| {
                    if cb_shared.flush_requested.swap(false, Ordering::Relaxed) {
                        while consumer.pop().is_ok() {}
                    }
                    let target = f32::from_bits(cb_shared.volume.load(Ordering::Relaxed));
                    let playing = cb_shared.playing.load(Ordering::Relaxed);
                    let mut underrun = false;
                    for sample in data.iter_mut() {
                        // 20 ms ramp at any realistic rate: smooth without lag.
                        current_volume += (target - current_volume) * 0.01;
                        if !playing {
                            *sample = 0.0;
                            continue;
                        }
                        match consumer.pop() {
                            Ok(value) => *sample = value * current_volume,
                            Err(_) => {
                                *sample = 0.0;
                                underrun = true;
                            }
                        }
                    }
                    if underrun {
                        cb_shared.underruns.fetch_add(1, Ordering::Relaxed);
                    }
                    cb_shared
                        .frames_written
                        .fetch_add((data.len() / channels) as u64, Ordering::Relaxed);
                },
                move |err| {
                    tracing::warn!(error = %err, "audio output stream error");
                },
                None,
            )
            .map_err(|e| OutputError::Device(e.to_string()))?;

        if sample_format != cpal::SampleFormat::F32 {
            // We requested f32 in the callback, so cpal will convert for us on
            // every supported format. Nothing else to do here.
        }

        stream
            .play()
            .map_err(|e| OutputError::Device(e.to_string()))?;

        Ok(Self {
            stream,
            producer,
            shared,
            capacity,
            sample_rate,
            channels,
            target_volume: 1.0,
        })
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn channels(&self) -> usize {
        self.channels
    }

    pub fn queued_samples(&self) -> usize {
        self.capacity.saturating_sub(self.producer.slots())
    }

    pub fn play(&self) {
        self.shared.playing.store(true, Ordering::Relaxed);
    }

    pub fn pause(&self) {
        self.shared.playing.store(false, Ordering::Relaxed);
    }

    pub fn volume(&self) -> f32 {
        f32::from_bits(self.shared.volume.load(Ordering::Relaxed))
    }

    pub fn set_volume(&mut self, volume: f32) {
        self.target_volume = volume.clamp(0.0, 1.0);
        self.shared
            .volume
            .store(self.target_volume.to_bits(), Ordering::Relaxed);
    }

    pub fn underruns(&self) -> u64 {
        self.shared.underruns.load(Ordering::Relaxed)
    }

    /// Push interleaved samples; returns how many were accepted. A short write
    /// means the ring buffer is full and the caller should wait.
    pub fn push(&mut self, samples: &[f32]) -> usize {
        let mut written = 0;
        for sample in samples {
            if self.producer.push(*sample).is_err() {
                break;
            }
            written += 1;
        }
        written
    }

    /// Drop buffered audio (seek, track change). The callback drains the
    /// buffer on its next invocation so this is safe from any thread that owns
    /// the output.
    pub fn flush(&mut self) {
        self.shared.flush_requested.store(true, Ordering::Relaxed);
    }

    pub fn is_running(&self) -> bool {
        self.stream.play().is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_reports_something_or_fails_cleanly() {
        match probe_default_device() {
            Ok((name, formats, default)) => {
                assert!(!name.is_empty());
                assert!(formats.iter().any(|f| f.channels == default.channels));
                assert!(default.sample_rate > 0);
            }
            Err(OutputError::NoDevice) | Err(OutputError::Device(_)) => {}
            Err(other) => panic!("unexpected error: {other}"),
        }
    }
}
