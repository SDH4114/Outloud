//! OpenAI's Whisper: the network, and reading windows of sound with it.

use super::{
    Op, mel,
    sampling::Rules,
    tokens::{END, START, Tokens},
    weights::Weights,
};
use crate::{Cancel, DecodeOptions, Error, Heard, Result, language, store};
use mlx_rs::{
    Array, Dtype,
    fast::scaled_dot_product_attention,
    nn::gelu,
    ops::{
        concatenate,
        indexing::{IndexOp, argmax_axis},
        softmax_axis,
    },
    transforms::{async_eval, eval},
};
use serde_json::Value;
use std::{ops::Range, path::Path};
use outloud_core::{Segment, chunker, repetition::loop_cut};

struct Sizes {
    mels: usize,
    audio_heads: i32,
    audio_layers: usize,
    vocabulary: usize,
    text_context: usize,
    text_heads: i32,
    text_layers: usize,
}

type KeyValues = (Array, Array);

pub struct Whisper {
    sizes: Sizes,
    weights: Weights,
    tokens: Tokens,
}

/// What was read in one window.
#[derive(Clone, Default)]
struct Row {
    tokens: Vec<u32>,
    language: Option<&'static str>,
    /// The next likeliest language's token, and how far behind it is, in logits.
    runner_up: Option<u32>,
    lead: f32,
    /// How sure the model is that nobody speaks.
    no_speech: f32,
    average: f32,
    /// The model got stuck repeating itself and was cut short.
    looped: bool,
    /// There was more to write than fits.
    is_cut: bool,
}

/// How to read a batch of windows.
struct How {
    /// Languages to choose from, as tokens.
    candidates: Vec<u32>,
    familiar: Vec<u32>,
    /// Language tokens to use, one for each window, instead of detecting.
    forced: Option<Vec<u32>>,
    prompt: Vec<u32>,
    timestamps: bool,
    temperature: f32,
    foreign: f32,
}

/// How far familiar languages are favoured, as a difference of logits.
const FAVOUR: f32 = 3.0;
/// How far ahead of the next language, in logits, one has to be to be taken at its word.
const SURE_LEAD: f32 = 6.0;
/// How much likelier another language must be before a phrase is taken out of the window's own, in logits.
const SWITCH_LEAD: f32 = 5.0;

impl Whisper {
    pub fn load(folder: &Path, config: &Value) -> Result<Self> {
        let size = |own: &str, other: &str| {
            let value = config.get(own).or(config.get(other)).and_then(Value::as_u64);
            value.map(|v| v as usize).ok_or_else(|| Error::UnsupportedModel(store::name(folder)))
        };
        let sizes = Sizes {
            mels: size("n_mels", "num_mel_bins")?,
            audio_heads: size("n_audio_head", "encoder_attention_heads")? as i32,
            audio_layers: size("n_audio_layer", "encoder_layers")?,
            vocabulary: size("n_vocab", "vocab_size")?,
            text_context: size("n_text_ctx", "max_target_positions")?,
            text_heads: size("n_text_head", "decoder_attention_heads")? as i32,
            text_layers: size("n_text_layer", "decoder_layers")?,
        };
        let tokens = Tokens::load(folder, sizes.vocabulary)?;
        let mut weights = Weights::load(folder, config, Dtype::Float16, canonical)?;
        let last = |side: &str, count: usize| format!("{side}.blocks.{}.mlp2.weight", count - 1);
        if !weights.has(&last("encoder", sizes.audio_layers)) || !weights.has(&last("decoder", sizes.text_layers)) {
            return Err(Error::ModelIncomplete(store::name(folder)));
        }
        if !weights.has("encoder.positional_embedding") {
            let (context, state) = (size("n_audio_ctx", "max_source_positions")?, size("n_audio_state", "d_model")?);
            weights.insert("encoder.positional_embedding", sinusoids(context, state).as_dtype(Dtype::Float16)?);
        }
        Ok(Self { sizes, weights, tokens })
    }

    // The network

    fn heads(x: &Array, heads: i32) -> Op<Array> {
        x.reshape(&[x.dim(0), x.dim(1), heads, -1])?.transpose_axes(&[0, 2, 1, 3])
    }

    fn key_values(&self, name: &str, x: &Array, heads: i32) -> Op<KeyValues> {
        let part = |which: &str| Self::heads(&self.weights.linear(&format!("{name}.{which}"), x)?, heads);
        Ok((part("key")?, part("value")?))
    }

    fn attend(&self, name: &str, x: &Array, to: &KeyValues, heads: i32, mask: Option<&Array>) -> Op<Array> {
        let q = Self::heads(&self.weights.linear(&format!("{name}.query"), x)?, heads)?;
        let scale = (q.dim(-1) as f32).powf(-0.5);
        let mixed = match mask {
            Some(mask) => scaled_dot_product_attention(&q, &to.0, &to.1, scale, mask, None)?,
            None => scaled_dot_product_attention(&q, &to.0, &to.1, scale, None, None)?,
        };
        let mixed = mixed.transpose_axes(&[0, 2, 1, 3])?.reshape(&[x.dim(0), x.dim(1), -1])?;
        self.weights.linear(&format!("{name}.out"), &mixed)
    }

    fn feed_forward(&self, block: &str, x: Array) -> Op<Array> {
        let h = self.weights.norm(&format!("{block}.mlp_ln"), &x)?;
        let h = gelu(self.weights.linear(&format!("{block}.mlp1"), &h)?)?;
        Ok(x + self.weights.linear(&format!("{block}.mlp2"), &h)?)
    }

    /// `mel` is `[batch, frames, mels]`. Fewer than 3000 frames encode a shorter window.
    fn encode(&self, mel: &Array) -> Op<Array> {
        let w = &self.weights;
        let mel = mel.as_dtype(w.get("encoder.conv1.weight").dtype())?;
        let h = gelu(w.conv1d("encoder.conv1", &mel, 1, 1, 1)?)?;
        let mut h = gelu(w.conv1d("encoder.conv2", &h, 2, 1, 1)?)?;
        let positions = w.get("encoder.positional_embedding").index(..h.dim(1)).as_dtype(h.dtype())?;
        h = h + positions;
        for i in 0..self.sizes.audio_layers {
            let block = format!("encoder.blocks.{i}");
            let normed = w.norm(&format!("{block}.attn_ln"), &h)?;
            let name = format!("{block}.attn");
            let kv = self.key_values(&name, &normed, self.sizes.audio_heads)?;
            h = h + self.attend(&name, &normed, &kv, self.sizes.audio_heads, None)?;
            h = self.feed_forward(&block, h)?;
        }
        w.norm("encoder.ln_post", &h)
    }

    /// Keys and values of the encoded audio, computed once per window.
    fn audio_key_values(&self, audio: &Array) -> Op<Vec<KeyValues>> {
        (0..self.sizes.text_layers)
            .map(|i| self.key_values(&format!("decoder.blocks.{i}.cross_attn"), audio, self.sizes.text_heads))
            .collect()
    }

    /// Logits after each of `tokens` (`[batch, count]`), which follow the `offset` tokens in `past`; of the last one only.
    fn read_on(&self, tokens: &Array, offset: i32, past: &mut Vec<KeyValues>, audio: &[KeyValues]) -> Op<Array> {
        let w = &self.weights;
        let count = tokens.dim(1);
        let mut h = w.embed("decoder.token_embedding", tokens)?;
        h = &h + w.get("decoder.positional_embedding").index(offset..offset + count).as_dtype(h.dtype())?;
        let mask = if count > 1 {
            debug_assert_eq!(offset, 0, "only the prompt is read in one go");
            let blocked = Array::full::<f32>(&[count, count], Array::from(f32::NEG_INFINITY))?;
            Some(mlx_rs::ops::triu(blocked, 1)?.as_dtype(h.dtype())?)
        } else {
            None
        };
        let heads = self.sizes.text_heads;
        for (i, audio) in audio.iter().enumerate() {
            let block = format!("decoder.blocks.{i}");
            let normed = w.norm(&format!("{block}.attn_ln"), &h)?;
            let name = format!("{block}.attn");
            let mut kv = self.key_values(&name, &normed, heads)?;
            if let Some(before) = past.get(i) {
                kv = (concatenate(&[&before.0, &kv.0], 2)?, concatenate(&[&before.1, &kv.1], 2)?);
            }
            h = h + self.attend(&name, &normed, &kv, heads, mask.as_ref())?;
            if i < past.len() { past[i] = kv } else { past.push(kv) }
            let normed = w.norm(&format!("{block}.cross_attn_ln"), &h)?;
            h = &h + self.attend(&format!("{block}.cross_attn"), &normed, audio, heads, None)?;
            h = self.feed_forward(&block, h)?;
        }
        let last = w.norm("decoder.ln", &h.index((.., -1, ..)))?;
        w.project("decoder.token_embedding", &last)?.as_dtype(Dtype::Float32)
    }

    // Reading

    /// `audio` is the encoder's output, `[batch, positions, state]`.
    fn read(&self, audio: &Array, how: &How, cancel: &Cancel) -> Result<Vec<Row>> {
        let batch = audio.dim(0) as usize;
        let kv = self.audio_key_values(audio)?;
        let mut rows = vec![Row { lead: f32::INFINITY, ..Default::default() }; batch];
        let mut languages = self.detect(&kv, how, &mut rows)?;
        if let Some(forced) = &how.forced {
            for (row, token) in rows.iter_mut().zip(forced) {
                row.language = self.tokens.language(*token);
                row.runner_up = None;
            }
            languages = forced.clone();
        }

        // [previous text] start, language, task[, no timestamps]
        let mut prefix: Vec<i32> = vec![];
        for language in &languages {
            prefix.extend(how.prompt.iter().chain(&[START, *language, self.tokens.transcribe()]).map(|t| *t as i32));
            if !how.timestamps {
                prefix.push(self.tokens.no_timestamps() as i32);
            }
        }
        let count = prefix.len() / batch;
        let limit = (self.sizes.text_context - count).min(if how.timestamps { 224 } else { 440 });
        let own: Vec<bool> = languages.iter().map(|t| self.tokens.language(*t).is_some_and(language::has_own_alphabet)).collect();
        let rules = Rules::new(&self.tokens, self.sizes.vocabulary, how.timestamps, how.temperature, how.foreign, &own)?;
        let mut state = rules.start(batch)?;
        let mut past = vec![];
        let prompt = Array::from_slice(&prefix, &[batch as i32, count as i32]);
        let mut next = rules.pick(self.read_on(&prompt, 0, &mut past, &kv)?, &mut state, true)?;
        async_eval([&next.0, &next.1])?;

        let mut sums = vec![0f32; batch];
        let mut finished = vec![false; batch];
        for step in 0..limit {
            cancel.check()?;
            // Queue the following step before reading this one, so the GPU never waits for us.
            let current = next.clone();
            if step + 1 < limit {
                let logits = self.read_on(&current.0.expand_dims(1)?, (count + step) as i32, &mut past, &kv)?;
                next = rules.pick(logits, &mut state, false)?;
                async_eval([&next.0, &next.1])?;
            }
            eval([&current.0, &current.1])?;
            let (picked, logs) = (current.0.as_slice::<i32>(), current.1.as_slice::<f32>());
            for (i, row) in rows.iter_mut().enumerate() {
                if finished[i] {
                    continue;
                }
                sums[i] += logs[i];
                if picked[i] as u32 == END {
                    finished[i] = true;
                    continue;
                }
                row.tokens.push(picked[i] as u32);
                if let Some(keep) = loop_cut(&row.tokens) {
                    row.tokens.truncate(keep);
                    row.looped = true;
                    finished[i] = true;
                }
            }
            if finished.iter().all(|f| *f) {
                break;
            }
        }
        for ((row, sum), finished) in rows.iter_mut().zip(sums).zip(finished) {
            row.average = sum / (row.tokens.len() + 1) as f32;
            row.is_cut = !finished;
        }
        Ok(rows)
    }

    /// What the model would open the transcript with.
    fn language_logits(&self, audio: &[KeyValues], count: usize) -> Op<Array> {
        let start = Array::from_slice(&vec![START as i32; count], &[count as i32, 1]);
        self.read_on(&start, 0, &mut vec![], audio)
    }

    /// Picks each window's language among the allowed ones, and notes how likely the window is to have no speech.
    fn detect(&self, audio: &[KeyValues], how: &How, rows: &mut [Row]) -> Op<Vec<u32>> {
        let logits = self.language_logits(audio, rows.len())?;
        let no_speech = softmax_axis(&logits, -1, None)?.index((.., self.tokens.no_speech() as i32));
        let favours: Vec<f32> = how.candidates.iter().map(|c| if how.familiar.contains(c) { FAVOUR } else { 0.0 }).collect();
        let scores = logits.take_axis(ids(&how.candidates), 1)? + Array::from_slice(&favours, &[favours.len() as i32]);
        // What was taken out of a bigger array isn't in one piece in memory until it's copied.
        let (scores, no_speech) = (scores.reshape(&[-1])?, no_speech.contiguous()?);
        eval([&scores, &no_speech])?;
        let (all, silence) = (scores.as_slice::<f32>(), no_speech.as_slice::<f32>());
        Ok(rows
            .iter_mut()
            .enumerate()
            .map(|(i, row)| {
                let own = &all[i * how.candidates.len()..][..how.candidates.len()];
                let mut ranked: Vec<_> = how.candidates.iter().zip(own).collect();
                ranked.sort_by(|a, b| b.1.total_cmp(a.1));
                row.language = self.tokens.language(*ranked[0].0);
                row.no_speech = silence[i];
                if let Some(second) = ranked.get(1) {
                    row.runner_up = Some(*second.0);
                    row.lead = ranked[0].1 - second.1;
                }
                *ranked[0].0
            })
            .collect())
    }

    /// How strongly each clip of `audio` sounds like its likeliest language rather than `main`, as a difference of
    /// logits; zero when they are the same.
    fn rivals(&self, main: u32, audio: &Array, how: &How) -> Op<Vec<(u32, f32)>> {
        let logits = self.language_logits(&self.audio_key_values(audio)?, audio.dim(0) as usize)?.take_axis(ids(&how.candidates), 1)?;
        let own = how.candidates.iter().position(|c| *c == main).unwrap_or(0) as i32;
        let best = argmax_axis(&logits, -1, None)?.as_dtype(Dtype::Int32)?;
        let lead = logits.max_axis(-1, None)? - logits.index((.., own));
        eval([&best, &lead])?;
        Ok(best.as_slice::<i32>().iter().zip(lead.as_slice::<f32>()).map(|(b, l)| (how.candidates[*b as usize], *l)).collect())
    }

    /// Reads the windows, in a second language or once more where the first reading isn't to be trusted.
    fn read_well(&self, audio: &Array, mut how: How, cancel: &Cancel) -> Result<Vec<Row>> {
        let mut rows = self.read(audio, &how, cancel)?;

        // Given the wrong language, Whisper doesn't stumble: it translates, or spells the words in the other
        // alphabet. So when two languages are close, read in both and keep the one that comes easier.
        let unsure: Vec<(usize, u32)> =
            rows.iter().enumerate().filter(|(_, r)| r.lead < SURE_LEAD).filter_map(|(i, r)| Some((i, r.runner_up?))).collect();
        if !unsure.is_empty() {
            how.forced = Some(unsure.iter().map(|(_, runner_up)| *runner_up).collect());
            let others = self.read(&take_rows(audio, unsure.iter().map(|(i, _)| *i))?, &how, cancel)?;
            for ((i, _), other) in unsure.into_iter().zip(others) {
                let pair: Vec<&str> = [rows[i].language, other.language].into_iter().flatten().collect();
                if !other.looped && (rows[i].looped || other.average > rows[i].average) {
                    rows[i] = other;
                }
                // With an accent both readings may come out as the same words: then the words tell the language.
                let told = language::guess(&self.tokens.decode(&rows[i].tokens), &pair).filter(|(_, sure)| *sure > 0.8);
                rows[i].language = told.map(|(code, _)| code).or(rows[i].language);
            }
        }

        // A window that went round in circles gets another go, without the prompt that may have caused it.
        for temperature in [0.2, 0.6] {
            let bad: Vec<usize> = (0..rows.len()).filter(|i| rows[*i].looped || rows[*i].average < -1.2).collect();
            if bad.is_empty() {
                break;
            }
            // The language is settled by now.
            how.forced = Some(bad.iter().map(|i| rows[*i].language.and_then(|l| self.tokens.of_language(l)).unwrap_or(START + 1)).collect());
            how.prompt = vec![];
            how.temperature = temperature;
            let again = self.read(&take_rows(audio, bad.iter().copied())?, &how, cancel)?;
            for (i, new) in bad.into_iter().zip(again) {
                if !new.looped && new.average > rows[i].average || rows[i].looped {
                    rows[i] = new;
                }
            }
        }
        Ok(rows)
    }

    /// Each window's parts: most are one, one in several languages is more.
    fn read_windows(&self, clips: &[&[f32]], options: &DecodeOptions, cancel: &Cancel) -> Result<Vec<Vec<(Range<usize>, Row)>>> {
        let mut window = mel::WINDOW;
        if options.short_window {
            // Room after the last word, or the model runs on; whole encoder positions are 320 samples.
            let longest = clips.iter().map(|c| c.len()).max().unwrap_or(0);
            window = window.min((longest + (options.room * 16_000.0) as usize).div_ceil(320) * 320);
        }
        let audio = self.encode(&mel::whisper(clips, window, self.sizes.mels)?)?;
        // Models before large-v3 have no Cantonese, but write it as Chinese.
        let token = |code: &String| self.tokens.of_language(code).or_else(|| self.tokens.of_language("zh").filter(|_| code == "yue"));
        let known = |codes: &[String]| codes.iter().filter_map(token).collect::<Vec<_>>();
        let how = || {
            let allowed = known(&options.languages);
            How {
                candidates: if allowed.is_empty() { self.tokens.all_languages() } else { allowed },
                familiar: known(&options.familiar),
                forced: None,
                prompt: self.tokens.prompt(&options.prompt),
                timestamps: options.timestamps,
                temperature: 0.0,
                foreign: options.foreign,
            }
        };
        let rows = self.read_well(&audio, how(), cancel)?;
        clips
            .iter()
            .zip(rows)
            .map(|(clip, row)| {
                if row.is_cut && clip.len() > 4 * 16_000 {
                    let middle = quiet_middle(clip);
                    let mut parts = self.read_windows(&[&clip[..middle]], options, cancel)?.concat();
                    let rest = self.read_windows(&[&clip[middle..]], options, cancel)?.concat();
                    parts.extend(rest.into_iter().map(|(r, row)| (r.start + middle..r.end + middle, row)));
                    return Ok(parts);
                }
                let Some(main) = row.language else { return Ok(vec![(0..clip.len(), row)]) };
                let runs = self.language_runs(clip, main, &how())?;
                if runs.len() < 2 {
                    return Ok(vec![(0..clip.len(), row)]);
                }
                let read = |run: &Range<usize>, language: &str| -> Result<Row> {
                    let single = DecodeOptions { languages: vec![language.into()], ..options.clone() };
                    let parts = self.read_windows(&[&clip[run.clone()]], &single, cancel)?;
                    Ok(parts.into_iter().flatten().next().map(|(_, row)| row).unwrap_or_default())
                };
                let mut switched = false;
                let mut parts = vec![];
                for (run, language) in runs {
                    let mut own = read(&run, main)?;
                    if language != main {
                        // Close languages are easily confused: keep the one the model reads with more ease.
                        let other = read(&run, language)?;
                        if other.average > own.average {
                            own = other;
                            switched = true;
                        }
                    }
                    parts.push((run, own));
                }
                // With foreign names in the prompt a phrase can be read well in the wrong language, yet still
                // be missing from the whole: clearly more text in the parts gives that away.
                let letters = |row: &Row| self.tokens.decode(&row.tokens).chars().filter(|c| c.is_alphabetic()).count();
                let found: usize = parts.iter().map(|(_, row)| letters(row)).sum();
                Ok(if switched || found as f64 > 1.15 * letters(&row) as f64 { parts } else { vec![(0..clip.len(), row)] })
            })
            .collect()
    }

    /// The parts of a window that may each be in a language of their own.
    ///
    /// Whisper writes a window in a single language and silently leaves out what it hears in another.
    /// So the beginning of each phrase is encoded by itself and asked for its language. (The encoded
    /// window won't do: every part of it already sounds like the window's main language.)
    fn language_runs(&self, clip: &[f32], main: &'static str, how: &How) -> Op<Vec<(Range<usize>, &'static str)>> {
        let Some(token) = self.tokens.of_language(main).filter(|_| how.candidates.len() > 1) else { return Ok(vec![]) };
        let phrases = chunker::phrases(clip, 3.0, 0.24);
        if phrases.len() < 2 {
            return Ok(vec![]);
        }
        let beginnings: Vec<&[f32]> = phrases.iter().map(|p| &clip[p.start..p.end.min(p.start + 6 * 16_000)]).collect();
        let window = (beginnings.iter().map(|b| b.len()).max().unwrap_or(0) + 16_000) / 320 * 320;
        let alone = self.encode(&mel::whisper(&beginnings, window, self.sizes.mels)?)?;
        let mut runs: Vec<(Range<usize>, &str)> = vec![];
        for (phrase, (rival, lead)) in phrases.into_iter().zip(self.rivals(token, &alone, how)?) {
            let language = if lead > SWITCH_LEAD { self.tokens.language(rival).unwrap_or(main) } else { main };
            match runs.last_mut() {
                Some(last) if last.1 == language => last.0.end = phrase.end,
                _ => runs.push((phrase, language)),
            }
        }
        Ok(runs)
    }

    pub fn decode(&self, samples: &[f32], windows: &[Range<usize>], options: &DecodeOptions, cancel: &Cancel) -> Result<Heard> {
        let clips: Vec<&[f32]> = windows.iter().map(|w| &samples[w.clone()]).collect();
        let mut heard = Heard::default();
        for (window, parts) in windows.iter().zip(self.read_windows(&clips, options, cancel)?) {
            for (part, row) in parts {
                let offset = (window.start + part.start) as f64 / 16_000.0;
                heard.segments.extend(self.segments(&row, offset, part.len() as f64 / 16_000.0));
                if let Some(language) = row.language {
                    *heard.languages.entry(language.into()).or_default() += part.len();
                }
            }
        }
        Ok(heard)
    }

    fn segments(&self, row: &Row, offset: f64, length: f64) -> Vec<Segment> {
        // Sure there's no speech and unsure of the words: they're made up.
        if row.no_speech > 0.6 && row.average < -0.8 {
            return vec![];
        }
        let first = self.tokens.first_timestamp();
        let mut result = vec![];
        let mut start = 0.0f64;
        let mut close = |words: &[u32], start: f64, end: f64| {
            let text = self.tokens.decode(words);
            if !text.trim().is_empty() {
                result.push(Segment::new(offset + start.min(length), offset + end.max(start).min(length), text.trim()));
            }
        };
        let mut from = 0;
        for (i, token) in row.tokens.iter().enumerate().filter(|(_, t)| **t >= first) {
            let time = (token - first) as f64 * 0.02;
            close(&row.tokens[from..i], start, time);
            (start, from) = (time, i + 1);
        }
        close(&row.tokens[from..], start, length);
        result
    }
}

/// The quietest moment of the middle third.
fn quiet_middle(clip: &[f32]) -> usize {
    const FRAME: usize = 1600;
    let third = clip.len() / 3;
    let power = |start: &usize| clip[*start..(*start + FRAME).min(clip.len())].iter().map(|s| s * s).sum::<f32>();
    let quietest = (third..2 * third).step_by(FRAME / 2).min_by(|a, b| power(a).total_cmp(&power(b)));
    quietest.map_or(clip.len() / 2, |start| start + FRAME / 2)
}

fn ids(tokens: &[u32]) -> Array {
    Array::from_slice(&tokens.iter().map(|t| *t as i32).collect::<Vec<_>>(), &[tokens.len() as i32])
}

fn take_rows(audio: &Array, rows: impl Iterator<Item = usize>) -> Op<Array> {
    let rows: Vec<i32> = rows.map(|r| r as i32).collect();
    audio.take_axis(Array::from_slice(&rows, &[rows.len() as i32]), 0)
}

fn sinusoids(length: usize, channels: usize) -> Array {
    let half = channels / 2;
    let step = 10_000f64.ln() / (half - 1) as f64;
    let angle = |t: usize, i: usize| t as f64 * (-step * i as f64).exp();
    let table: Vec<f32> = (0..length)
        .flat_map(|t| (0..channels).map(move |i| if i < half { angle(t, i).sin() } else { angle(t, i - half).cos() } as f32))
        .collect();
    Array::from_slice(&table, &[length as i32, channels as i32])
}

/// The OpenAI name for a weight, whichever layout the model uses. `None` for weights that aren't needed.
fn canonical(name: &str, array: Array) -> Op<Option<(String, Array)>> {
    if name == "alignment_heads" || name.ends_with("proj_out.weight") {
        return Ok(None);
    }
    let is_other = [".layers.", "embed_", ".layer_norm."].iter().any(|part| name.contains(part)) || name.starts_with("model.");
    if !is_other {
        return Ok(Some((name.into(), array)));
    }
    let mut name = name.strip_prefix("model.").unwrap_or(name).to_string();
    // Order matters: the encoder-attention and layer-norm names contain the shorter ones.
    for (from, to) in [
        (".layers.", ".blocks."),
        ("self_attn_layer_norm", "attn_ln"),
        ("encoder_attn_layer_norm", "cross_attn_ln"),
        ("final_layer_norm", "mlp_ln"),
        ("encoder_attn", "cross_attn"),
        ("self_attn", "attn"),
        ("q_proj", "query"),
        ("k_proj", "key"),
        ("v_proj", "value"),
        ("out_proj", "out"),
        (".fc1.", ".mlp1."),
        (".fc2.", ".mlp2."),
        ("encoder.layer_norm", "encoder.ln_post"),
        ("decoder.layer_norm", "decoder.ln"),
        ("embed_positions.weight", "positional_embedding"),
        ("embed_tokens", "token_embedding"),
    ] {
        name = name.replace(from, to);
    }
    // PyTorch keeps convolution weights as [out, in, width].
    let is_convolution = name.starts_with("encoder.conv") && name.ends_with("weight");
    let array = if is_convolution { array.transpose_axes(&[0, 2, 1])? } else { array };
    Ok(Some((name, array)))
}
