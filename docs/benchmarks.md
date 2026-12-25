# Benchmarks

Measured on 24 and 25 December 2026 on a MacBook Pro M3 Pro (18 GB), **on battery in Low Power Mode with other apps open**. Compare rows within a table; absolute times vary between tables and should be better on mains power.

Audio: public FLEURS clips, 12 each in Russian, English and Azerbaijani, 36 in all. WER is the word error rate against the reference text; with 12 clips a language, differences of a point or two mean nothing.

## Engine against engine

Six clips (70 s), three rounds, taking turns. The other app is the Whisper dictation app used before (whisper.cpp-style GGUF, Metal), best of two runs per clip.

| | Speed, times real time |
|---|---|
| Other app, large-v3 Q8 | 7.2–7.6 |
| Natter, large-v3 8-bit | 10.1–10.5 |
| Natter, turbo 8-bit | 17.9–18.0 |
| Natter, turbo 4-bit | 19.1–19.7 |

The same model is about 1.4 times faster on MLX; with turbo 4-bit it is about 2.6 times. Measured before the language check below was added.

## Choosing the model

All 36 clips, any language allowed, before the language check. Rows were run at different moments, so read the accuracy, not small differences in time.

| Model | Size | Median | WER ru | WER en | WER az |
|---|---|---|---|---|---|
| turbo 4-bit (default) | 466 MB | 604 ms | 4.2% | 5.5% | 27.0% |
| turbo 8-bit | 867 MB | 645 ms | 4.2% | 6.0% | 21.7% |
| turbo fp16 | 1617 MB | 679 ms | 4.2% | 6.0% | 22.6% |
| large-v3 8-bit | 1264 MB | 1566 ms | 5.1% | 5.1% | 23.5% |

Turbo fp16 and large-v3 gain nothing over turbo 8-bit, so the app doesn't offer them.

### The figures in the app

All 36 clips again on 25 December, any language allowed, **with** the language check, in three runs one after another. These are what the Models page shows, except the last two rows, which aren't offered.

| Model | Size | Median | Speed | WER en | WER ru | WER az |
|---|---|---|---|---|---|---|
| turbo 4-bit (default) | 466 MB | 784 ms | 11.4 | 5.5% | 4.2% | 30.4% |
| turbo 8-bit | 867 MB | 832 ms | 10.9 | 6.0% | 4.2% | 25.2% |
| small 8-bit | 261 MB | 260 ms | 31.5 | 7.8% | 13.4% | 67.0% |
| base 8-bit | 80 MB | 108 ms | 75.9 | 9.7% | 25.9% | 87.0% |
| tiny 8-bit | 43 MB | 73 ms | 93.9 | 13.8% | 32.9% | 105.2% |
| medium 4-bit | 438 MB | 673 ms | 13.3 | 6.5% | 7.9% | 47.0% |
| large-v3 8-bit | 1264 MB | 1249 ms | 7.0 | 5.1% | 5.1% | 24.8% |

Medium is hardly faster than turbo and makes more mistakes; large-v3 is slower and no more accurate.

## Live text

Encoding only as much of the window as there is audio: median 270 ms against about 600 ms. Less accurate (ru 6.0%, en 10.1%), so it is used only for text shown while talking.

## Several languages in one recording

Whisper writes a window in one language and drops what it hears in another. Nine recordings of three sentences, the middle one in another language:

| | WER |
|---|---|
| Whole window | 47.4% |
| Each phrase asked for its language | 15.3% |
| The same, with a list of six names as the prompt | 14.7% |

Cost on single-language clips: median about 820 ms against 626 ms. A recording that does switch takes much longer, about 4 s for 16 to 28 s of speech, because its parts are decoded again. Russian and English accuracy doesn't change. Azerbaijani goes from 27.0% to 29.1% when any language is allowed (taken for Turkish) and to 28.3% when languages are limited to ru, en, az. With one language chosen the check is skipped.

What didn't work: telling a phrase's language from the already encoded window (WER 108%), and using few letters per second as a sign of loss (the ranges overlap).

## Expected language

On the first 1.5 s of a clip the language is wrong in 13 of 36 cases. Favouring the last dictated language by 3 logits gives 9 of 36, all Azerbaijani. A wrong expectation changed nothing on 3 s of speech (3 of 36 either way) or on whole clips (0 of 36).

## Run it

`natter-cli bench <refs.json> <model>...`, where refs.json lists `{file, lang, text, secs}` with 16-bit mono 16 kHz WAV files beside it.
