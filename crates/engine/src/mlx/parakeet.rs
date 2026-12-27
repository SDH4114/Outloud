//! NVIDIA's Parakeet TDT: a Conformer encoder, and a small network that writes tokens while moving along the audio.
//! It jumps ahead by as long as each token lasts, so it never runs on after the speech or repeats itself.

use super::{Op, mel, number, weights::Weights};
use crate::{Cancel, DecodeOptions, Error, Heard, Piece, Result, phrases, store};
use mlx_rs::{
    Array, Dtype,
    fast::scaled_dot_product_attention,
    fft::rfft,
    nn::{glu, relu, silu},
    ops::{
        abs, as_strided, conv2d,
        indexing::{Ellipsis, IndexOp, argmax_axis},
        log, matmul, pad, sigmoid, split_equal, sqrt, stack, tanh, zeros_dtype,
    },
    transforms::eval,
};
use serde_json::Value;
use std::{ops::Range, path::Path};

pub struct Parakeet {
    weights: Weights,
    vocabulary: Vec<String>,
    durations: Vec<usize>,
    fft: usize,
    layers: usize,
    size: i32,
    heads: i32,
    subsampling: usize,
    kernel: i32,
    scales_input: bool,
    memories: usize,
    filters: Array,
    window: Array,
}

struct Token {
    id: usize,
    /// Seconds from the beginning.
    start: f64,
    end: f64,
}

/// Hidden state and cell of each layer of the network that remembers what was written.
type Memory = Vec<(Array, Array)>;

impl Parakeet {
    pub fn load(folder: &Path, config: &Value) -> Result<Self> {
        let unsupported = || Error::UnsupportedModel(store::name(folder));
        let encoder = &config["encoder"];
        let int = |value: &Value| value.as_u64().map(|v| v as usize).ok_or_else(unsupported);
        let fft = int(&config["preprocessor"]["n_fft"])?;
        let bands = int(&config["preprocessor"]["features"])?;
        // 25 ms, in the middle of the transform.
        const LENGTH: usize = 400;
        let margin = fft.checked_sub(LENGTH).ok_or_else(unsupported)? / 2;
        let window: Vec<f32> = (0..fft)
            .map(|i| match i.checked_sub(margin).filter(|i| *i < LENGTH) {
                Some(i) => (0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / (LENGTH - 1) as f64).cos()) as f32,
                None => 0.0,
            })
            .collect();
        let layers = int(&encoder["n_layers"])?;
        let (size, heads) = (int(&encoder["d_model"])?, int(&encoder["n_heads"])?);
        let memories = int(&config["decoder"]["prednet"]["pred_rnn_layers"])?;
        if layers == 0 || heads == 0 || size % heads != 0 || memories == 0 {
            return Err(unsupported());
        }
        let keep = |name: &str, array| Ok((!name.starts_with("ctc_decoder")).then(|| (name.to_string(), array)));
        let weights = Weights::load(folder, config, Dtype::Bfloat16, keep)?;
        let last = [
            "joint.joint_net.2.weight".to_string(),
            format!("encoder.layers.{}.norm_out.weight", layers - 1),
            format!("decoder.prediction.dec_rnn.lstm.{}.Wx", memories - 1),
        ];
        if !last.iter().all(|name| weights.has(name)) {
            return Err(Error::ModelIncomplete(store::name(folder)));
        }
        let strings = |value: &Value| value.as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect::<Vec<_>>();
        let numbers = |value: &Value| value.as_array().into_iter().flatten().filter_map(Value::as_u64).map(|v| v as usize).collect::<Vec<_>>();
        let (vocabulary, durations) = (strings(&config["joint"]["vocabulary"]), numbers(&config["model_defaults"]["tdt_durations"]));
        // Every token, silence, and how long it lasts: a number beyond the lists would end the reading.
        if weights.get(&last[0]).dim(0) as usize != vocabulary.len() + 1 + durations.len() {
            return Err(unsupported());
        }
        Ok(Self {
            weights,
            vocabulary,
            durations,
            fft,
            layers,
            size: size as i32,
            heads: heads as i32,
            subsampling: int(&encoder["subsampling_factor"])?,
            kernel: int(&encoder["conv_kernel_size"])? as i32,
            scales_input: encoder["xscaling"] == true,
            memories,
            filters: mel::filters(bands, fft),
            window: Array::from_slice(&window, &[fft as i32]),
        })
    }

    // Hearing

    /// Log-mel features, each band evened out over the clip: `[1, frames, bands]`.
    fn features(&self, samples: &[f32]) -> Op<Array> {
        let mut signal = vec![0f32; samples.len() + self.fft];
        // Lifts the high sounds, as in training.
        for (i, sample) in samples.iter().enumerate() {
            signal[self.fft / 2 + i] = sample - if i > 0 { 0.97 * samples[i - 1] } else { 0.0 };
        }
        let frames = (samples.len() / mel::HOP + 1) as i32;
        let signal = Array::from_slice(&signal, &[signal.len() as i32]);
        let windows = as_strided(&signal, &[frames, self.fft as i32][..], &[mel::HOP as i64, 1][..], None)?;
        let power = abs(rfft(windows * &self.window, None, -1)?)?.square()?;
        let mel = log(matmul(power, &self.filters)? + 2f32.powi(-24))?;
        let even = &mel - mel.mean_axis(0, true)?;
        let deviation = sqrt(even.square()?.sum_axis(0, true)? / (frames - 1).max(1) as f32)?;
        (even / (deviation + 1e-5f32)).expand_dims(0)?.as_dtype(Dtype::Bfloat16)
    }

    /// Eight frames become one.
    fn subsample(&self, mel: &Array) -> Op<Array> {
        let conv = |i: usize, x: &Array, stride: i32, padding: i32, groups: i32| -> Op<Array> {
            let name = format!("encoder.pre_encode.conv.{i}");
            let out = conv2d(x, self.weights.get(&format!("{name}.weight")), (stride, stride), (padding, padding), (1, 1), groups)?;
            Ok(out + self.weights.get(&format!("{name}.bias")))
        };
        let mut h = relu(conv(0, &mel.expand_dims(3)?, 2, 1, 1)?)?;
        for step in 1..self.subsampling.trailing_zeros() as usize {
            let i = step * 3 - 1;
            h = conv(i, &h, 2, 1, h.dim(3))?;
            h = relu(conv(i + 1, &h, 1, 0, 1)?)?;
        }
        // [1, time, band, channel] to [1, time, channel · band]
        let flat = h.transpose_axes(&[0, 1, 3, 2])?.reshape(&[1, h.dim(1), -1])?;
        self.weights.linear("encoder.pre_encode.out", &flat)
    }

    /// Sines for every distance between two moments, from the farthest ahead to the farthest behind.
    fn positions(&self, count: i32) -> Op<Array> {
        let (length, half) = (2 * count - 1, self.size / 2);
        let rate = |i: i32| (-(10_000f64.ln()) * (2 * i) as f64 / self.size as f64).exp();
        let mut table = Vec::with_capacity((length * self.size) as usize);
        for position in 0..length {
            let distance = (count - 1 - position) as f64;
            table.extend((0..half).flat_map(|i| [(distance * rate(i)).sin() as f32, (distance * rate(i)).cos() as f32]));
        }
        Array::from_slice(&table, &[1, length, self.size]).as_dtype(Dtype::Bfloat16)
    }

    fn attend(&self, name: &str, x: &Array, positions: &Array) -> Op<Array> {
        let w = &self.weights;
        let (count, heads, size) = (x.dim(1), self.heads, self.size / self.heads);
        let split = |part: &str, x: &Array| w.linear(&format!("{name}.{part}"), x)?.reshape(&[1, -1, heads, size]);
        let q = split("linear_q", x)?;
        let k = split("linear_k", x)?.transpose_axes(&[0, 2, 1, 3])?;
        let v = split("linear_v", x)?.transpose_axes(&[0, 2, 1, 3])?;
        let p = split("linear_pos", positions)?.transpose_axes(&[0, 2, 3, 1])?;
        let scale = (size as f32).powf(-0.5);

        // Scores by distance, shifted so that each row lines up with the moments attended to.
        let by_distance = matmul((&q + w.get(&format!("{name}.pos_bias_v"))).transpose_axes(&[0, 2, 1, 3])?, p)?;
        let zero = number(0.0, &by_distance)?;
        let shifted = pad(by_distance, &[(0, 0), (0, 0), (0, 0), (1, 0)], zero, None)?.reshape(&[1, heads, 2 * count, count])?;
        let shifted = shifted.index((.., .., 1.., ..)).reshape(&[1, heads, count, 2 * count - 1])?.index((Ellipsis, ..count));
        let mask = Weights::times(&shifted, scale)?;

        let q = (q + w.get(&format!("{name}.pos_bias_u"))).transpose_axes(&[0, 2, 1, 3])?;
        let mixed = scaled_dot_product_attention(q, k, v, scale, &mask, None)?;
        w.linear(&format!("{name}.linear_out"), &mixed.transpose_axes(&[0, 2, 1, 3])?.reshape(&[1, count, -1])?)
    }

    fn convolution(&self, name: &str, x: &Array) -> Op<Array> {
        let w = &self.weights;
        let h = glu(w.conv1d(&format!("{name}.pointwise_conv1"), x, 1, 0, 1)?, 2)?;
        let h = w.conv1d(&format!("{name}.depthwise_conv"), &h, 1, (self.kernel - 1) / 2, h.dim(2))?;
        let norm = |part: &str| w.get(&format!("{name}.batch_norm.{part}"));
        let variance = norm("running_var");
        let h = (h - norm("running_mean")) * (variance + number(1e-5, variance)?).rsqrt()? * norm("weight") + norm("bias");
        w.conv1d(&format!("{name}.pointwise_conv2"), &silu(h)?, 1, 0, 1)
    }

    fn encode(&self, mel: &Array) -> Op<Array> {
        let w = &self.weights;
        let mut x = self.subsample(mel)?;
        if self.scales_input {
            x = Weights::times(&x, (self.size as f32).sqrt())?;
        }
        let positions = self.positions(x.dim(1))?;
        for i in 0..self.layers {
            let layer = format!("encoder.layers.{i}");
            let feed_forward = |n: usize, x: &Array| -> Op<Array> {
                let h = w.norm(&format!("{layer}.norm_feed_forward{n}"), x)?;
                let h = silu(w.linear(&format!("{layer}.feed_forward{n}.linear1"), &h)?)?;
                Weights::times(&w.linear(&format!("{layer}.feed_forward{n}.linear2"), &h)?, 0.5)
            };
            x = &x + feed_forward(1, &x)?;
            x = &x + self.attend(&format!("{layer}.self_attn"), &w.norm(&format!("{layer}.norm_self_att"), &x)?, &positions)?;
            x = &x + self.convolution(&format!("{layer}.conv"), &w.norm(&format!("{layer}.norm_conv"), &x)?)?;
            x = &x + feed_forward(2, &x)?;
            x = w.norm(&format!("{layer}.norm_out"), &x)?;
        }
        Ok(x)
    }

    // Writing

    /// Takes in the last token, `None` at the beginning.
    fn remember(&self, token: Option<usize>, memory: &Memory) -> Op<(Array, Memory)> {
        let w = &self.weights;
        let mut x = match token {
            Some(token) => w.embed("decoder.prediction.embed", &Array::from_slice(&[token as i32], &[1]))?,
            None => zeros_dtype(&[1, memory[0].0.dim(1)], Dtype::Bfloat16)?,
        };
        let mut next = vec![];
        for (i, (hidden, cell)) in memory.iter().enumerate() {
            let part = |which: &str| w.get(&format!("decoder.prediction.dec_rnn.lstm.{i}.{which}"));
            let gates = matmul(&x, part("Wx").t())? + matmul(hidden, part("Wh").t())? + part("bias");
            let parts = split_equal(gates, 4, -1)?;
            let cell = sigmoid(&parts[1])? * cell + sigmoid(&parts[0])? * tanh(&parts[2])?;
            x = sigmoid(&parts[3])? * tanh(&cell)?;
            next.push((x.clone(), cell));
        }
        Ok((x, next))
    }

    /// `samples` are 16 kHz, at most half a minute or so.
    fn transcribe(&self, samples: &[f32], cancel: &Cancel) -> Result<Vec<Token>> {
        // Shorter than a frame of the encoder there's nothing to hear.
        if samples.len() <= 1_600 {
            return Ok(vec![]);
        }
        let w = &self.weights;
        let heard = w.linear("joint.enc", &self.encode(&self.features(samples)?)?)?.index(0);
        eval([&heard])?;

        let blank = self.vocabulary.len();
        let seconds = 0.01 * self.subsampling as f64;
        let zeros = zeros_dtype(&[1, w.get("decoder.prediction.dec_rnn.lstm.0.Wh").dim(1)], Dtype::Bfloat16)?;
        let (output, mut memory) = self.remember(None, &vec![(zeros.clone(), zeros); self.memories])?;
        let mut written = w.linear("joint.pred", &output)?;
        let mut tokens = vec![];
        let (mut step, mut stuck) = (0, 0);
        while step < heard.dim(0) as usize {
            if step % 32 == 0 {
                cancel.check()?;
            }
            let at = step as i32;
            let scores = w.linear("joint.joint_net.2", &relu(heard.index(at..at + 1) + &written)?)?.index(0);
            let split = blank as i32 + 1;
            let best = [scores.index(..split), scores.index(split..)].map(|s| argmax_axis(s, -1, None));
            let [token, lasting] = best;
            let best = stack(&[token?, lasting?], 0)?.as_dtype(Dtype::Int32)?;
            eval([&best])?;
            let (token, lasting) = (best.as_slice::<i32>()[0] as usize, best.as_slice::<i32>()[1] as usize);
            let mut ahead = self.durations[lasting];
            if token == blank {
                ahead = ahead.max(1);
            } else {
                tokens.push(Token { id: token, start: step as f64 * seconds, end: (step + ahead) as f64 * seconds });
                let (output, next) = self.remember(Some(token), &memory)?;
                memory = next;
                written = w.linear("joint.pred", &output)?;
            }
            // Several tokens may share a moment, but not without end.
            stuck = if ahead == 0 { stuck + 1 } else { 0 };
            if stuck == 10 {
                (ahead, stuck) = (1, 0);
            }
            step += ahead;
        }
        Ok(tokens)
    }

    pub fn decode(&self, samples: &[f32], windows: &[Range<usize>], options: &DecodeOptions, cancel: &Cancel) -> Result<Heard> {
        let mut heard = Heard::default();
        for window in windows {
            // The last token may be said to last longer than the sound does.
            let length = window.len() as f64 / 16_000.0;
            let pieces = self.transcribe(&samples[window.clone()], cancel)?.into_iter().map(|token| {
                let piece = &self.vocabulary[token.id];
                let is_mark = piece.starts_with('<') && piece.ends_with('>');
                Piece { text: if is_mark { String::new() } else { piece.replace('▁', " ") }, start: token.start.min(length), end: token.end.min(length) }
            });
            heard.segments.extend(phrases(pieces, window.start as f64 / 16_000.0, options.timestamps));
        }
        Ok(heard)
    }
}
