# Talky

## Purpose
On-device dictation and transcription for the Mac, for anyone in any language. Speed is the reason it exists.

## What it does
Hold a key and talk: live text in an overlay, final text typed into the front app. Video/audio files to text with times, export and a way back to the original file. A sound page for just playing or recording, with an editor. Speaking one language and typing another. A model store with measured accuracy and speed, plus the user’s own models. Voice inbox into a daily note, voice editing, snippets, per-app styles, project words, history.

## Status
Prototype, 0.5.0, in daily use by its author. Checked by driving the app with recorded speech (`scripts/trial.sh`). The agent can’t check a real microphone, the global modifier shortcut or typing into other apps, which need permissions only the user can give.

## Stack
Swift 6, SwiftUI + AppKit, macOS 26+, Apple silicon. MLX Swift, swift-transformers (tokenizer), swift-huggingface (downloads). Apple’s Translation, FoundationModels and NaturalLanguage. AVFoundation, ffmpeg as an optional fallback.

## Structure
- `Core/`: package `SpeechCore`, pure logic without MLX or UI, with fast tests.
- `Sources/SpeechEngine/`: Whisper (`Whisper/`) and Parakeet TDT (`Parakeet/`) on MLX, `WhisperEngine`, `MediaDecoder`, `SoundWriter` (export), `ModelStore`.
- `Sources/Talky/`: the app. `App/` (`AppModel` ties it together, `Trial` drives it in tests), `Dictation/`, `Files/`, `Sound/` (the editor), `System/` (shortcuts, recorder, sound, typing, translator, assistant), `Views/`.
- `Sources/talky-cli/`: transcribe and benchmark from the terminal.
- `scripts/`, `Resources/` (Info.plist, entitlements, Russian in `ru.lproj`), `docs/` (benchmarks, design, plan).
- `hand/`: a third-party app kept locally for reference. Git-ignored; copy no code from it and don't name it in the app.

## Architecture
Shortcut → `ShortcutCenter` → `PressLogic` → `Dictation.start`. `Recorder` collects 16 kHz mono. `Dictation.preview` decodes the unfinished stretch over and over (`shortWindow`) into `LiveText`, and decodes a stretch for good once a pause ends it. On release only the tail is left; then cleanup, snippets, translation, style, history, `Typist`.
`WhisperEngine` is an actor on its own thread. A window is decoded whole; if it has several phrases, each is asked for its language and those in another are decoded separately. When two languages are close, both are tried and the surer text wins. It reads `config.json` to tell Parakeet from Whisper; Parakeet takes no prompt and no language, and none of the language checks apply.
`LiveText` shows a word once two guesses agree on it. `ForeignWords` puts back words the final reading spelled in another alphabet than the overlay did.
`LanguageUse` counts what was dictated in which language, in `Preferences.heard`, since the history forgets: it keeps the last `keepsLast` dictations and as many files.
The sidebar has five rows; `RootView.Place` also holds the history’s filters and the pages behind Settings.
Closing the main window makes the app an accessory (menu bar only); `AppModel.show` brings window and Dock icon back.
Sound editor: a file is decoded to a 48 kHz stereo raw file that is memory-mapped and unlinked (`SoundSource`); `SoundEdit` is a list of clips pointing into it, so edits are instant and undo keeps old lists. `SoundDesk` holds the state, `SoundPlayer` renders the list as it plays, `WaveView` draws it, `SoundCommand` is the one table of actions and keys.
Files go through `FileQueue`, which waits between batches while someone dictates.

## Commands
- `swift test --package-path Core`: logic tests.
- `xcodebuild test -scheme Talky-Package -destination 'platform=macOS,arch=arm64' -derivedDataPath build -skipMacroValidation -only-testing:SpeechEngineTests`: engine and media tests.
- `scripts/build.sh <Talky|talky-cli> [Release|Debug]`: one product.
- `scripts/app.sh [Release|Debug|Trial]`: `dist/Talky.app`.
- `TALKY_BUILD_SETTINGS="SWIFT_EMIT_LOC_STRINGS=YES" scripts/app.sh Trial && scripts/strings.py`: strings without a Russian translation. A build without the setting makes it report nonsense.
- `scripts/trial.sh start speech.wav`, then `press`, `release`, `file <path>`, `place files`, `sound <path>`, `key <keys>`, `shot <folder>`, `quit`: drives a Debug or Trial build on throwaway data and its own clipboard. Commands are in `App/Trial.swift`.
- `/usr/bin/log show --last 5m --info --predicate 'subsystem == "com.amikolabs.talky"'`: timings.

## Conventions
- Logic that can be tested without a GPU or UI goes in `Core`.
- Comments say why. UI copy is plain English with curly quotes. What people said is set in serif, the rest in the system face; `Color.voice` is the only accent.
- Keep an optimisation or a model only if `docs/benchmarks.md` shows it helps.

## Decisions
- Own Whisper decoder: the existing Swift package neither detects the language nor takes a prompt.
- Turbo 4-bit by default: fastest, as accurate in Russian and English. 8-bit is offered for less common languages; small, base and tiny for speed. Medium and large-v3 are there because people look for them; turbo is the better choice.
- No language comes first anywhere: lists go by name, and only the Mac’s settings and what was dictated say what someone speaks. The Models page has one accuracy for all, as only three languages were measured.
- Words in Latin letters get 3 logits more in languages with another alphabet, or “deploy” is written “деплой”. More than that harms plain speech.
- A style that changes the language is dropped: Apple’s model likes to answer in the language of the instructions.
- Never favour the last dictated language: it turned accented English into Russian. See `docs/benchmarks.md`.
- Parakeet is offered but not the default: it writes nonsense outside its 25 languages.
- Languages downloaded for translation belong to macOS and have no API to list them: `TranslationLanguages` reads the package names in `/System/Library/AssetsV2`.
- Made-up phrases (`TextCleanup.inventions`) are dropped when they are a whole stretch; only subtitle credits and the like are also dropped behind real words.
- Own models are multilingual Whisper or Parakeet TDT `.safetensors` only. Removing one added as a folder never touches the folder.
- Apple’s translator first, the assistant for pairs it doesn’t know, and the original text with a notice if both fail. Apple’s on-device model doesn’t know Azerbaijani: it returned Russian unchanged.
- The editor's keys go through an event monitor by key code, not menu shortcuts: single letters mustn't be taken from text fields, and must work in a Russian layout.
- Sound recordings go straight to a WAV in the app's `Recordings` folder, so nothing is lost on a crash.
- Settings are saved as one JSON, read over the defaults, so a new setting needs only a default value.
- ⌥Space by default, the user’s choice; lone modifiers work too. Combinations go through Carbon hot keys, which need no permission.
- The words matter most: text goes to history before typing, and a failed style still types the plain text.
- Text is typed as key events (`Keystroke`) and stays off the clipboard unless the user chooses pasting or copying. A line break is ⇧↩, since ↩ would send a chat message. By itself only voice editing uses ⌘C, for apps that don’t share their selection, and it restores the clipboard.

## Gotchas
- `swift build` can't compile MLX's shaders; use the scripts.
- Ad hoc signing: `app.sh` sets the requirement to the bundle identifier so that permissions should outlive a rebuild (not verified).
- The first model load after a build takes seconds (shader compilation), so the model is warmed at launch.
- `AVAssetReader` blocks its thread while macOS decodes, which may need one of Swift's few shared threads: read through `BlockingExecutor`, or many files at once hang for good.
- Ask with sheets, not `runModal` inside a `Task`: that blocks the main queue.
- Don't replace `dist/Talky.app` while it runs.
- Speech levels are judged relative to the recording. Absolute thresholds dropped quiet voices.
- Time comparisons need alternating runs: Low Power Mode and other apps change the GPU's speed twofold.
