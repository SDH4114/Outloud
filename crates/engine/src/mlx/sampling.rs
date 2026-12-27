//! What may follow what in Whisper's text: no stray symbols, and timestamps in pairs that never go back.
//! Everything stays on the GPU, so choosing a token doesn't stall the next step.

use super::{
    Op,
    tokens::{END, START, Tokens},
};
use mlx_rs::{
    Array, Dtype,
    nn::log_softmax,
    ops::{
        indexing::{argmax_axis, take_along_axis},
        maximum, select, zeros_dtype,
    },
    random::categorical,
};

pub struct State {
    last: Array,
    before_last: Array,
    latest_timestamp: Array,
    done: Array,
}

pub struct Rules {
    timestamps: bool,
    temperature: f32,
    end: Array,
    first_timestamp: Array,
    ids: Array,
    always: Array,
    at_start: Array,
    is_timestamp: Array,
    blocked: Array,
    /// What each token gains in each window, `[batch, vocabulary]`.
    gain: Option<Array>,
}

impl Rules {
    /// `foreign` is how far words in Latin letters are favoured in the windows where `own_alphabet` says so.
    pub fn new(tokens: &Tokens, vocabulary: usize, timestamps: bool, temperature: f32, foreign: f32, own_alphabet: &[bool]) -> Op<Self> {
        let size = vocabulary as i32;
        let gain = if foreign > 0.0 && own_alphabet.contains(&true) {
            let mut words = vec![0f32; vocabulary];
            tokens.latin_word_starts.iter().for_each(|id| words[*id as usize] = foreign);
            let rows: Vec<f32> = own_alphabet.iter().map(|own| *own as u8 as f32).collect();
            Some(Array::from_slice(&rows, &[rows.len() as i32, 1]) * Array::from_slice(&words, &[size]))
        } else {
            None
        };
        let first = tokens.first_timestamp() as usize;
        let mut mask = vec![0f32; vocabulary];
        tokens.suppressed.iter().for_each(|id| mask[*id as usize] = f32::NEG_INFINITY);
        mask[START as usize..first].fill(f32::NEG_INFINITY);
        if !timestamps {
            mask[first..].fill(f32::NEG_INFINITY);
        }
        let always = Array::from_slice(&mask, &[size]);
        // Not a lone space, and not an empty transcript.
        mask[220] = f32::NEG_INFINITY;
        mask[END as usize] = f32::NEG_INFINITY;
        if timestamps {
            // Open with a time in the first second.
            mask[..first].fill(f32::NEG_INFINITY);
            mask[first + 51..].fill(f32::NEG_INFINITY);
        }
        let ids = Array::from_slice(&(0..size).collect::<Vec<i32>>(), &[size]);
        let first_timestamp = Array::from(first as i32);
        Ok(Self {
            timestamps,
            temperature,
            end: Array::from(END as i32),
            is_timestamp: ids.ge(&first_timestamp)?,
            first_timestamp,
            ids,
            always,
            at_start: Array::from_slice(&mask, &[size]),
            blocked: Array::from(f32::NEG_INFINITY),
            gain,
        })
    }

    pub fn start(&self, batch: usize) -> Op<State> {
        let zeros = zeros_dtype(&[batch as i32], Dtype::Int32)?;
        let done = zeros_dtype(&[batch as i32], Dtype::Bool)?;
        // No token at all; 0 is “!”.
        let none = &zeros - Array::from(1i32);
        Ok(State { last: none.clone(), before_last: none, latest_timestamp: zeros, done })
    }

    /// The next token of each window, and the logarithm of its likelihood.
    pub fn pick(&self, raw: Array, state: &mut State, first: bool) -> Op<(Array, Array)> {
        let mut logits = raw + if first { &self.at_start } else { &self.always };
        if self.timestamps && !first {
            let after = state.last.ge(&self.first_timestamp)?;
            let zero = Array::from(0i32);
            let paired = after.logical_and(state.before_last.ge(&self.first_timestamp)?.logical_or(state.before_last.lt(zero)?)?)?;
            let must_pair = after.logical_and(paired.logical_not()?)?;
            // A closing time may be repeated to open the next phrase; otherwise time moves on.
            let later = &state.latest_timestamp + Array::from(1i32);
            let floor = select(&must_pair, &state.latest_timestamp, later)?.expand_dims(1)?;
            let stamp = self.is_timestamp.logical_and(paired.expand_dims(1)?.logical_or(self.ids.lt(&floor)?)?)?;
            let words = self.ids.lt(&self.end)?.logical_and(must_pair.expand_dims(1)?)?;
            logits = select(stamp.logical_or(words)?, &self.blocked, &logits)?;

            // When a time is likelier than any one word, it is time for a time.
            let logs = log_softmax(&logits, -1)?;
            let time = select(&self.is_timestamp, &logs, &self.blocked)?.logsumexp_axis(-1, None)?;
            let word = select(&self.is_timestamp, &self.blocked, &logs)?.max_axis(-1, None)?;
            let not_now = time.gt(word)?.expand_dims(1)?.logical_and(self.is_timestamp.logical_not()?)?;
            logits = select(not_now, &self.blocked, &logits)?;
        }
        // The likelihood stays the model's own.
        let logs = log_softmax(&logits, -1)?;
        if let Some(gain) = &self.gain {
            logits = logits + gain;
        }
        let token = if self.temperature > 0.0 {
            categorical(logits / self.temperature, -1, None, None)?
        } else {
            argmax_axis(logits, -1, None)?
        };
        let token = select(&state.done, &self.end, token.as_dtype(Dtype::Int32)?)?;
        let likelihood = take_along_axis(&logs, token.expand_dims(1)?, 1)?.squeeze_axes(&[1])?;
        let likelihood = select(&state.done, Array::from(0f32), likelihood)?;

        state.before_last = std::mem::replace(&mut state.last, token.clone());
        let before = maximum(&state.latest_timestamp, &self.first_timestamp - Array::from(1i32))?;
        state.latest_timestamp = select(token.ge(&self.first_timestamp)?, &token, before)?;
        state.done = state.done.logical_or(token.eq(&self.end)?)?;
        Ok((token, likelihood))
    }
}
