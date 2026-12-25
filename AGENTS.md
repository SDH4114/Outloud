# Natter

## Purpose
On-device dictation and transcription for one person's Mac. Speed is the reason it exists.

## What it does
Hold a key and talk: live text in an overlay, final text typed into the front app. Video/audio files to text with times, export and a way back to the original file. A model store with measured accuracy and speed. Voice inbox into a daily note, voice editing, snippets, per-app styles, project words, history.

## Status
Prototype, 0.1.0. Checked by driving the app with recorded speech (`scripts/trial.sh`). Not yet checked: a real microphone, the global modifier shortcut and typing into other apps, which need permissions only the user can give.

## Stack
Swift 6, SwiftUI + AppKit, macOS 26+, Apple silicon. MLX Swift, swift-transformers (tokenizer), swift-huggingface (downloads). AVFoundation, ffmpeg as an optional fallback.

## Structure
- `Core/`: package `NatterCore`, pure logic without MLX or UI, with fast tests.
- `Sources/NatterEngine/`: Whisper on MLX (`Whisper/`), `WhisperEngine`, `MediaDecoder`, `ModelStore`.
- `Sources/Natter/`: the app. `App/` (`AppModel` ties it together, `Trial` drives it in tests), `Dictation/`, `Files/`, `System/` (shortcuts, recorder, typing, assistant), `Views/`.
- `Sources/natter-cli/`: transcribe and benchmark from the terminal.
- `scripts/`, `Resources/` (Info.plist, entitlements), `docs/` (benchmarks, design, plan).
- `hand/`: a third-party app kept locally for reference. Git-ignored; copy no code from it and don't name it in the app.

## Architecture
Shortcut → `ShortcutCenter` → `PressLogic` → `Dictation.start`. `Recorder` collects 16 kHz mono. `Dictation.preview` decodes the unfinished stretch over and over (`shortWindow`) into `LiveText`, and decodes a stretch for good once a pause ends it. On release only the tail is left; then cleanup, snippets, style, history, `Typist`.
`WhisperEngine` is an actor on its own thread. A window is decoded whole; if it has several phrases, each is asked for its language and those in another are decoded separately.
Files go through `FileQueue`, which waits between batches while someone dictates.

## Commands
- `swift test --package-path Core`: logic tests.
- `xcodebuild test -scheme Natter-Package -destination 'platform=macOS,arch=arm64' -derivedDataPath build -skipMacroValidation -only-testing:NatterEngineTests`: engine and media tests.
- `scripts/build.sh <Natter|natter-cli> [Release|Debug]`: one product.
- `scripts/app.sh [Release|Debug|Trial]`: `dist/Natter.app`.
- `scripts/trial.sh start speech.wav`, then `press`, `release`, `file <path>`, `place files`, `shot <folder>`, `quit`: drives a Debug or Trial build on throwaway data and its own clipboard. Commands are in `App/Trial.swift`.
- `/usr/bin/log show --last 5m --info --predicate 'subsystem == "com.amikolabs.natter"'`: timings.

## Conventions
- Logic that can be tested without a GPU or UI goes in `Core`.
- Comments say why. UI copy is plain English with curly quotes. What people said is set in serif, the rest in the system face; `Color.voice` is the only accent.
- Keep an optimisation or a model only if `docs/benchmarks.md` shows it helps.

## Decisions
- Own Whisper decoder: the existing Swift package neither detects the language nor takes a prompt.
- Turbo 4-bit by default: fastest, as accurate in Russian and English. 8-bit is offered for less common languages; small, base and tiny for speed. Medium and large-v3 are left out: turbo beats them.
- ⌥Space by default, the user’s choice; lone modifiers work too. Combinations go through Carbon hot keys, which need no permission.
- The words matter most: text goes to history before typing, and a failed style still types the plain text.
- Text is typed as key events (`Keystroke`), never put on the clipboard. A line break is ⇧↩, since ↩ would send a chat message. Only voice editing may use ⌘C, for apps that don’t share their selection, and it restores the clipboard.

## Gotchas
- `swift build` can't compile MLX's shaders; use the scripts.
- Ad hoc signing: `app.sh` sets the requirement to the bundle identifier so that permissions should outlive a rebuild (not verified).
- The first model load after a build takes seconds (shader compilation), so the model is warmed at launch.
- Don't replace `dist/Natter.app` while it runs.
- Speech levels are judged relative to the recording. Absolute thresholds dropped quiet voices.
- Time comparisons need alternating runs: Low Power Mode and other apps change the GPU's speed twofold.
