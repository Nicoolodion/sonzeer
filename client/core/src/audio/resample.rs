//! Sample-rate conversion for the cases where the output device cannot take
//! the track's native rate. Bit-exact playback is preferred: the engine only
//! resamples after `supported_output_configs` rejects the native format.

use rubato::{FftFixedIn, Resampler};

#[derive(Debug, thiserror::Error)]
pub enum ResampleError {
    #[error("resampler construction failed: {0}")]
    Build(String),
    #[error("resampler process failed: {0}")]
    Process(String),
}

/// Streaming interleaved resampler. Input may arrive in arbitrary sizes; only
/// whole internal chunks are emitted, so latency is bounded by `chunk_size`.
pub struct ChannelResampler {
    inner: FftFixedIn<f32>,
    channels: usize,
    chunk_size: usize,
    pending: Vec<Vec<f32>>,
    input_rate: u32,
    output_rate: u32,
}

impl ChannelResampler {
    pub fn new(
        input_rate: u32,
        output_rate: u32,
        channels: usize,
        chunk_size: usize,
    ) -> Result<Option<Self>, ResampleError> {
        if input_rate == output_rate || channels == 0 {
            return Ok(None);
        }
        let chunk_size = chunk_size.max(64);
        let inner = FftFixedIn::<f32>::new(
            input_rate as usize,
            output_rate as usize,
            chunk_size,
            2,
            channels,
        )
        .map_err(|e| ResampleError::Build(e.to_string()))?;
        Ok(Some(Self {
            inner,
            channels,
            chunk_size,
            pending: vec![Vec::with_capacity(chunk_size); channels],
            input_rate,
            output_rate,
        }))
    }

    pub fn input_rate(&self) -> u32 {
        self.input_rate
    }

    pub fn output_rate(&self) -> u32 {
        self.output_rate
    }

    /// Push interleaved input, get back interleaved output (possibly empty).
    pub fn process_interleaved(&mut self, input: &[f32]) -> Result<Vec<f32>, ResampleError> {
        let frames = input.len() / self.channels;
        let mut out =
            Vec::with_capacity(frames * self.output_rate as usize / self.input_rate as usize + 8);
        let mut frame = 0;
        while frame < frames {
            let base = frame * self.channels;
            for channel in 0..self.channels {
                self.pending[channel].push(input[base + channel]);
            }
            frame += 1;
            if self.pending[0].len() == self.chunk_size {
                let chunk = self
                    .inner
                    .process(&self.pending, None)
                    .map_err(|e| ResampleError::Process(e.to_string()))?;
                let produced = chunk.first().map(|c| c.len()).unwrap_or(0);
                out.reserve(produced * self.channels);
                for frame in 0..produced {
                    out.extend(chunk.iter().map(|channel| channel[frame]));
                }
                for buffer in self.pending.iter_mut() {
                    buffer.clear();
                }
            }
        }
        Ok(out)
    }

    /// Flush the remainder, padding with silence to the next full chunk.
    pub fn finish(&mut self) -> Result<Vec<f32>, ResampleError> {
        if self.pending[0].is_empty() {
            return Ok(Vec::new());
        }
        for buffer in self.pending.iter_mut() {
            buffer.resize(self.chunk_size, 0.0);
        }
        let chunk = self
            .inner
            .process(&self.pending, None)
            .map_err(|e| ResampleError::Process(e.to_string()))?;
        let produced = chunk.first().map(|c| c.len()).unwrap_or(0);
        let mut out = Vec::with_capacity(produced * self.channels);
        for frame in 0..produced {
            out.extend(chunk.iter().map(|channel| channel[frame]));
        }
        for buffer in self.pending.iter_mut() {
            buffer.clear();
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equal_rates_do_not_resample() {
        let resampler = ChannelResampler::new(48_000, 48_000, 2, 1024).unwrap();
        assert!(resampler.is_none());
    }

    #[test]
    fn downsampling_produces_the_expected_ratio() {
        let mut resampler = ChannelResampler::new(48_000, 44_100, 2, 1024)
            .unwrap()
            .expect("resampler");
        let frames = 48_000;
        let mut input = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let sample = (i as f32 / 48_000.0 * 440.0 * std::f32::consts::TAU).sin() * 0.5;
            input.push(sample);
            input.push(-sample);
        }
        let mut output = resampler.process_interleaved(&input).unwrap();
        output.extend(resampler.finish().unwrap());
        assert!(!output.is_empty());
        assert!(output.iter().all(|s| s.is_finite()));
        let out_frames = output.len() / 2;
        let expected = 44_100f32;
        let ratio = out_frames as f32 / expected;
        assert!((ratio - 1.0).abs() < 0.02, "ratio {ratio}");
    }
}
