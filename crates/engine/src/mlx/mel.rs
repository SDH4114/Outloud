//! The log-mel picture of sound that models read.

use super::Op;
use mlx_rs::{
    Array,
    fft::rfft,
    ops::{abs, as_strided, log10, matmul, maximum},
};
use std::f64::consts::PI;

pub const HOP: usize = 160;
const FFT: usize = 400;
/// Whisper's 30 seconds.
pub const WINDOW: usize = 30 * 16_000;

/// `[clips, frames, mels]`: every clip padded with silence to `samples`.
pub fn whisper(clips: &[&[f32]], samples: usize, mels: usize) -> Op<Array> {
    let pad = FFT / 2;
    let length = samples + 2 * pad;
    let mut padded = vec![0f32; length * clips.len()];
    for (row, clip) in padded.chunks_exact_mut(length).zip(clips) {
        let count = clip.len().min(samples);
        row[pad..pad + count].copy_from_slice(&clip[..count]);
        // Mirror the edges, as the model's training features did.
        for i in 1..=pad {
            row[pad - i] = row[pad + i];
            row[pad + samples - 1 + i] = row[pad + samples - 1 - i];
        }
    }
    let hann: Vec<f32> = (0..FFT).map(|i| (0.5 - 0.5 * (2.0 * PI * i as f64 / FFT as f64).cos()) as f32).collect();
    let signal = Array::from_slice(&padded, &[clips.len() as i32, length as i32]);
    let shape = [clips.len() as i32, (samples / HOP) as i32, FFT as i32];
    let windows = as_strided(&signal, &shape[..], &[length as i64, HOP as i64, 1][..], None)?;
    let power = abs(rfft(windows * Array::from_slice(&hann, &[FFT as i32]), None, -1)?)?.square()?;
    let mel = matmul(power, filters(mels, FFT))?;
    let log = log10(maximum(mel, Array::from(1e-10f32))?)?;
    let peak = log.max_axes(&[1, 2], true)?;
    Ok((maximum(log, peak - 8.0f32)? + 4.0f32) / 4.0f32)
}

/// Slaney-style triangular filters, `[fft / 2 + 1, mels]`.
pub fn filters(mels: usize, fft: usize) -> Array {
    let step = 6.4f64.ln() / 27.0;
    let to_mel = |hz: f64| if hz < 1000.0 { hz * 3.0 / 200.0 } else { 15.0 + (hz / 1000.0).ln() / step };
    let to_hz = |mel: f64| if mel < 15.0 { mel * 200.0 / 3.0 } else { 1000.0 * (step * (mel - 15.0)).exp() };
    let top = to_mel(8000.0);
    let edges: Vec<f64> = (0..mels + 2).map(|i| to_hz(top * i as f64 / (mels + 1) as f64)).collect();
    let bins = fft / 2 + 1;
    let mut table = Vec::with_capacity(bins * mels);
    for bin in 0..bins {
        let hz = bin as f64 * 16_000.0 / fft as f64;
        table.extend(edges.windows(3).map(|e| {
            let (rise, fall) = ((hz - e[0]) / (e[1] - e[0]), (e[2] - hz) / (e[2] - e[1]));
            (rise.min(fall).max(0.0) * 2.0 / (e[2] - e[0])) as f32
        }));
    }
    Array::from_slice(&table, &[bins as i32, mels as i32])
}
