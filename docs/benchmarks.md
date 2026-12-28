# Benchmarks

Measured on 24 and 25 December 2026 on a MacBook Pro M3 Pro (18 GB), **on battery in Low Power Mode with other apps open**. Compare rows within a table; absolute times vary between tables and should be better on mains power.

Audio: public FLEURS clips, 12 each in Russian, English and Azerbaijani, 36 in all. WER is the word error rate against the reference text; with 12 clips a language, differences of a point or two mean nothing.

## Engine against engine

Six clips (70 s), three rounds, taking turns. The other app is the Whisper dictation app used before (whisper.cpp-style GGUF, Metal), best of two runs per clip.

| | Speed, times real time |
|---|---|
| Other app, large-v3 Q8 | 7.2–7.6 |
| Outloud, large-v3 8-bit | 10.1–10.5 |
| Outloud, turbo 8-bit | 17.9–18.0 |
| Outloud, turbo 4-bit | 19.1–19.7 |

The same model is about 1.4 times faster on MLX; with turbo 4-bit it is about 2.6 times. Measured before the language check below was added.

## Choosing the model

All 36 clips, any language allowed, before the language check. Rows were run at different moments, so read the accuracy, not small differences in time.

| Model | Size | Median | WER ru | WER en | WER az |
|---|---|---|---|---|---|
| turbo 4-bit (default) | 466 MB | 604 ms | 4.2% | 5.5% | 27.0% |
| turbo 8-bit | 867 MB | 645 ms | 4.2% | 6.0% | 21.7% |
| turbo fp16 | 1617 MB | 679 ms | 4.2% | 6.0% | 22.6% |
| large-v3 8-bit | 1264 MB | 1566 ms | 5.1% | 5.1% | 23.5% |

Turbo fp16 gains nothing over turbo 8-bit, so the app doesn't offer it.

### The figures in the app

All 36 clips again on 25 December, any language allowed, with the language check described below. The Models page shows bars from the average of the three languages.

| Model | Size | Median | Speed | WER en | WER ru | WER az |
|---|---|---|---|---|---|---|
| turbo 4-bit (default) | 466 MB | 729 ms | 11.9 | 5.5% | 4.2% | 30.4% |
| turbo 8-bit | 867 MB | 759 ms | 11.3 | 6.0% | 4.2% | 25.2% |
| large-v3 8-bit | 1264 MB | 1289 ms | 6.6 | 4.6% | 5.1% | 25.2% |
| medium 4-bit | 438 MB | 741 ms | 10.4 | 6.5% | 7.9% | 44.3% |
| small 8-bit | 261 MB | 387 ms | 22.0 | 7.8% | 13.4% | 67.4% |
| base 8-bit | 80 MB | 168 ms | 50.3 | 9.7% | 26.4% | 87.8% |
| tiny 8-bit | 43 MB | 98 ms | 65.9 | 13.8% | 32.9% | 103.5% |

Medium is no faster than turbo and makes more mistakes; large-v3 is much slower and about as accurate. Both are offered because people look for them, and described as such.

### Parakeet

Measured on 27 December in our own MLX port, next to turbo in the same run. 24 clips in English and Russian; v2 and 110M know only English, so 12.

| Model | Size | Median | Speed | WER en | WER ru |
|---|---|---|---|---|---|
| whisper turbo 4-bit | 466 MB | 596 ms | 13.8 | 5.5% | 4.2% |
| parakeet v3 4-bit | 472 MB | 82 ms | 105 | 5.1% | 7.9% |
| parakeet v3 8-bit | 744 MB | 83 ms | 93 | 6.0% | 8.8% |
| parakeet ultra | 1254 MB | 99 ms | 81 | 6.0% | 5.6% |
| parakeet v2 4-bit | 466 MB | 76 ms | 105 | 5.1% | – |
| parakeet 110M | 459 MB | 51 ms | 134 | 6.5% | – |

About seven times faster than turbo, as accurate in English and less so in Russian. An hour of speech takes 47 s, with a memory peak of 1.8 GB. 8-bit gains nothing over 4-bit, so the app doesn't offer it. Outside its 25 European languages v3 writes nonsense (every word wrong in Arabic, Hebrew, Hindi, Japanese, Korean, Turkish and Chinese), which is why turbo stays the default. On the 17 mixed sentences it gets 35% of the Russian ones' words wrong, ultra 25.5%, turbo 10%. Ultra ran at another moment, next to v3 at 83 times real time: they are equally fast.

### ggml models

Measured on 27 December with the Rust engine on Metal, the same 36 clips, any language allowed. These are what the Windows version uses; its own speed hasn't been measured on a real Windows computer. On a Mac the Whisper and Parakeet rows are slower than the same models on MLX.

| Model | Size | Median | Speed | WER en | WER ru | WER az |
|---|---|---|---|---|---|---|
| whisper turbo Q4 | 536 MB | 739 ms | 13.6 | 7.4% | 3.7% | 29.9% |
| whisper turbo Q8 | 886 MB | 1024 ms | 9.7 | 6.0% | 3.7% | 23.4% |
| whisper small Q8 | 270 MB | 279 ms | 34.8 | 7.8% | 13.4% | 64.1% |
| whisper base Q8 | 85 MB | 115 ms | 83.8 | 9.2% | 24.5% | 89.6% |
| whisper tiny Q8 | 46 MB | 72 ms | 98.5 | 14.3% | 35.2% | 106.9% |
| parakeet v3 Q4 | 485 MB | 123 ms | 83.6 | 6.5% | 7.9% | – |
| parakeet ultra Q4 | 486 MB | 163 ms | 61.5 | 5.5% | 6.0% | – |
| parakeet v2 Q4 | 475 MB | 143 ms | 68.4 | 6.0% | – | – |
| gigaam multilingual v2 Q4 | 465 MB | 177 ms | 56.3 | 6.5% | 3.2% | 5.6% |
| gigaam v4 Q8 | 255 MB | 131 ms | 78.6 | 5.1% | 5.6% | – |
| cohere transcribe 2.0 Q4 | 1405 MB | 202 ms | 40.5 | 3.7% | – | – |
| cohere transcribe 2.0 nano Q8 | 528 MB | 130 ms | 77.0 | 4.6% | – | – |
| qwen3-asr 0.6B Q8 | 850 MB | 459 ms | 20.5 | 6.9% | 10.6% | – |

A dash is a language the model doesn't know. GigaAM Multilingual is far better than Whisper in Azerbaijani, but these are read sentences from a public set that it may have been trained on. It writes nonsense outside its languages, and on the 17 mixed sentences it takes 5 for another language (turbo none), so turbo stays the default. Canary 1B v2 isn't offered: it can't tell the language, and wrote Russian speech in English.

### TinyASR

Measured on 29 December through `outloud-tiny`, on the processor (4 threads), while other apps were compiling: the speed is what it reached in the quieter runs, and fell to a third of that in the others. The same 36 clips.

| Model | Size | Median | Speed | WER en | WER ru | WER az |
|---|---|---|---|---|---|---|
| en-ru-uk and tr-az | 71 MB | 143 ms | 60.8 | 8.8% | 9.7% | 9.5% |

No clip was taken for another language, whether three were allowed or any. In Azerbaijani it makes a third of turbo's mistakes, in Russian twice as many. On the 17 mixed sentences 19% of the Russian ones' words are wrong when ru, en, de and es are allowed (turbo 10%), and `live` rewrites 9% of the words shown. It reads a window in one language, so recordings that switch are bad: 43.8% on the nine of them (turbo 15.3%). Speech in a language that isn't among those chosen gives no text at all. So turbo stays the default.

### The Windows build

Run under CrossOver on the same Mac, processor only, two clips: Parakeet v3 without a mistake, Whisper Tiny with 1 wrong word of 15 in English and 8 of 26 in Russian (macOS: 1 and 10). With Vulkan, which goes through MoltenVK there, shaders failed to compile and the text was nonsense. Whether Vulkan works with a real Windows driver is not known yet; the app falls back to the processor when it fails, and it can be switched off in Settings.

## Live text

Encoding only the audio plus some silence is quicker than a whole window. With 2 s of silence the model often said everything twice and made more mistakes; from 26 December it is 6 s. All 36 clips, then 17 short sentences mixing two languages (13 with English words read by a Russian, German or Spanish voice, 4 spliced from two voices):

| Silence | Median, short sentences | WER ru | WER en | WER, mixed Russian |
|---|---|---|---|---|
| 2 s | 139 ms | 6.0% | 10.1% | 33.6% |
| 4 s | 172 ms | 3.7% | 6.5% | 37.2% |
| 6 s | 215 ms | 3.7% | 6.5% | 20.4% |
| 10 s | 287 ms | 4.2% | 6.5% | 21.9% |

`outloud-cli live` replays speech at its own pace and counts words that were on screen and then changed. On the 17 sentences:

| | Words rewritten | First text after |
|---|---|---|
| Every guess shown, 2 s of silence | 77% | 1.8 s |
| Every guess shown, 6 s | 54% | 1.8 s |
| Only what two guesses agree on, 6 s, foreign words favoured | 1% | 1.6 s |

## Foreign words in a sentence

Whisper likes to spell English words in the alphabet of the rest: “деплой” for “deploy”. Favouring tokens that begin a word in Latin letters, in languages with another alphabet (17 sentences, and the 36 clips):

| Logits | WER, mixed Russian | WER ru |
|---|---|---|
| 0 | 18.2% | 4.2% |
| 1.5 | 16.8% | 4.2% |
| 3 (used) | 10.9% | 4.2% |
| 4.5 | 12.4% | 6.5% |

Leaving out words of one or two letters gives 10.2%. Two sentences each in Ukrainian, Greek, Japanese, Chinese, Korean, Hindi, Arabic and Hebrew come out the same with and without it. Giving the final decoding the live text as a prompt didn't help, and 5 of 36 clips were taken for another language.

## Several languages in one recording

Whisper writes a window in one language and drops what it hears in another. Nine recordings of three sentences, the middle one in another language:

| | WER |
|---|---|
| Whole window | 47.4% |
| Each phrase asked for its language | 15.3% |
| The same, with a list of six names as the prompt | 14.7% |

Cost on single-language clips: median about 820 ms against 626 ms. A recording that does switch takes much longer, about 4 s for 16 to 28 s of speech, because its parts are decoded again. Russian and English accuracy doesn't change. Azerbaijani goes from 27.0% to 29.1% when any language is allowed (taken for Turkish) and to 28.3% when languages are limited to ru, en, az. With one language chosen the check is skipped.

What didn't work: telling a phrase's language from the already encoded window (WER 108%), and using few letters per second as a sign of loss (the ranges overlap).

## Which language is it

The first version favoured the last dictated language by 3 logits. After a Russian dictation, English spoken with a Russian accent was then taken for Russian in 10 of 12 recordings, and one was written in Russian letters.

Now nothing is favoured. When the two likeliest languages are less than 6 logits apart, the speech is decoded in both and the text the model is surer of is kept. With turbo 4-bit, 12 recordings each (made with macOS voices, the accented ones with a Russian voice reading English):

| | Wrong language | WER |
|---|---|---|
| English with a Russian accent | 0 of 12 | 0% |
| English | 0 of 12 | 0% |
| Russian | 0 of 12 | 0% |

The same with only Russian spoken before. The 36 FLEURS clips: 0 wrong. Recordings that switch language: 15.3%, as before.

## Run it

`outloud-cli bench <refs.json> <model>...`, where refs.json lists `{file, lang, text, secs}` with 16-bit mono 16 kHz WAV files beside it.
