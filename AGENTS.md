# Outloud

## Purpose
On-device dictation and transcription for the Mac and Windows, for anyone in any language. Speed is the reason it exists.

## What it does
Hold a key and talk: live text in an overlay, final text typed into the front app. Video/audio files to text with times, export and a way back to the original file. A sound page for just playing or recording, with a multitrack editor. Speaking one language and typing another. A model store with measured accuracy and speed, plus the user’s own models. Voice inbox into a daily note, voice editing, snippets, per-app styles, project words, history, updates from GitHub. The interface speaks ten languages.

## Status
Version 1.1.0 on the branch `main`: everything in Rust, with a Windows build. It was called Talky up to 0.7 and is Outloud since 2026-12-27, by the user's choice. The repository is `SDH4114/Outloud` on GitHub, public since 2026-12-28; `rust` was its main branch until 1.1.0. The release v1.1.0 has the builds for both systems. The app's own updates and the download links need it to stay public. Installing an update has only been tried against a local server. The Swift app, 0.5.0, is in daily use by its author and stays in the repository (`Core/`, `Sources/`, `Resources/`, `Package.swift`) until they agree to drop it; it keeps the name Talky, and don't add to it.
Mac: checked by driving the app with recorded speech (`scripts/try.sh`). Windows: built on a Mac; recognition on the processor and the system layer's tests ran in CrossOver. **Never run on real Windows**: the window, the microphone, shortcuts and Vulkan are unchecked there.
The agent can't check a real microphone, the global shortcut or typing into other apps on a Mac: they need permissions only the user can give.

## Stack
Rust 2024. Interface: Dioxus 0.7 desktop (a system web view: WebKit, WebView2) with plain CSS. Speech: mlx-rs (Mac only, own Whisper and Parakeet decoders) and transcribe-cpp (ggml: GGUF and whisper.cpp files; Metal, Vulkan or processor). cpal, symphonia, ffmpeg as an optional fallback, ureq. objc2 on the Mac, `windows` 0.61 on Windows.

## Structure
- `crates/core/`: logic without models or UI, with fast tests.
- `crates/engine/`: `mlx/` (Mac only), `ggml.rs`, `worker.rs` (`Speech`: one thread owns the model), `store.rs` (models on offer, downloads), `media.rs`, `writer.rs` (export).
- `crates/app/`: the app. `app.rs` ties it together, `dictation.rs`, `files.rs`, `desk.rs` (sound editor), `updates.rs` (looks for a new version and installs it), `shell.rs` (windows, tray, hot keys), `prefs.rs`, `earlier.rs` (takes data over from Talky), `trial.rs`; `ui/` the pages; `sys/mac.rs` and `sys/windows.rs` have the same functions; `assets/` CSS, icons, `strings/` (a file for each language of the interface), `mac/` (the few strings macOS reads), `logo/` (the drawings the icons are made from), `languages.tsv` (names of languages).
- `crates/cli/`: `outloud-cli`, to transcribe and benchmark.
- `crates/tiny/`: `outloud-tiny`, a program of its own that runs TinyASR for `engine/src/tiny.rs`: requests in JSON with the sound after them, answers in JSON. GPL.
- `.cargo/mac.cmake`, `scripts/`, `docs/` (benchmarks, design, plan).

## Architecture
Shortcut → `shell` → `PressLogic` → `dictation`. The recorder collects 16 kHz mono. The preview decodes the unfinished stretch over and over into `LiveText`, and decodes a stretch for good once a pause ends it. On release only the tail is left; then cleanup, snippets, translation, style, history, `typist`.
`store::format` picks the engine by the file: a folder with `.safetensors` is MLX, `.gguf`/`.bin` is ggml. The MLX Whisper decodes a window whole; if it has several phrases, each is asked for its language and those in another are decoded separately. When two languages are close, both are tried and the surer text wins. ggml models have no such checks.
A ggml model that fails on the graphics card is loaded again on the processor; a setting (not on the Mac) keeps it off the card.
`LiveText` shows a word once two guesses agree on it. `foreign` puts back words the final reading spelled in another alphabet than the overlay did.
State lives in `App`, outside the interface; `changed(Topic::…)` tells components, which subscribe with `use_topic`. Work runs on threads (`go`), never in the interface.
Closing the main window leaves the app in the menu bar or tray; `App::show` brings it back.
Sound editor: a file is decoded to a 48 kHz stereo raw file that is memory-mapped. `core::mix::Mix` is tracks of clips; a clip is a window onto a `SoundEdit`, a list of pieces pointing into such files. So edits are instant and undo keeps old lists. `desk.rs` holds the state and the gestures, `ui/wave.rs` finds what is under the pointer. `commands.rs` is the one table of actions and keys.
Files wait between batches while someone dictates.

## Commands
- `cargo test --workspace`: all tests.
- `cargo build -p outloud --features trial`, then `scripts/try.sh`: drives the app on throwaway data. Commands are in `crates/app/src/trial.rs`.
- `scripts/mac.sh [trial]`: `dist/mac/Outloud.app`, and `dist/Outloud-<version>-mac.zip` for a release.
- `scripts/windows.sh`: `dist/Outloud-<version>-windows.zip`, built on a Mac. `scripts/windows.sh test` builds the tests to run on Windows or in CrossOver.
- `scripts/logo.sh`: the icons, from `assets/logo/*.svg`.
- `target/release/outloud-cli bench <refs.json> <model>…`: accuracy and speed.
- `python3 scripts/words.py`: strings missing from `ru.strings`, which a test holds the other languages to; what it still lists now are names and keys.
- The Swift app: `scripts/app.sh`, `swift test --package-path Core`.

## Conventions
- Logic that can be tested without a GPU or UI goes in `crates/core`.
- Comments say why. UI copy is plain English with curly quotes. What people said is set in serif, the rest in the system face; `Color.voice` is the only accent.
- Keep an optimisation or a model only if `docs/benchmarks.md` shows it helps.

## Decisions
- MLX on the Mac only, by the user's wish; ggml elsewhere. On a Mac the store shows only the ggml models that MLX lacks.
- TinyASR is GPL, so it is never linked into the app: `outloud-tiny` runs beside it. In the store it is one model, whose files are fetched for the languages chosen in Settings, or the likely ones (`store::lacks`, `App::fetch_languages`).
- The Permissions card is always in Settings, and in the tray’s menu. It also lets one try the shortcut: macOS lets several apps register the same one and reports no conflict (tried: also with `kEventHotKeyExclusive`), so `View::taken` misses most of them.
- Own Whisper decoder on MLX: checks the language of each phrase, which nothing ready-made does.
- GigaAM Multilingual is the best in Azerbaijani by far, yet turbo stays the default: outside its 21 languages it writes nonsense.
- Canary isn't offered: it can't tell the language and translated Russian speech into English.
- Turbo 4-bit by default: fastest, as accurate in Russian and English. 8-bit is offered for less common languages; small, base and tiny for speed. Medium and large-v3 are there because people look for them; turbo is the better choice.
- No language comes first anywhere: lists go by name, and only the Mac’s settings and what was dictated say what someone speaks. The Models page has one accuracy for all, as only three languages were measured.
- Words in Latin letters get 3 logits more in languages with another alphabet, or “deploy” is written “деплой”. More than that harms plain speech.
- A style that changes the language is dropped: Apple’s model likes to answer in the language of the instructions.
- Never favour the last dictated language: it turned accented English into Russian. See `docs/benchmarks.md`.
- Parakeet is offered but not the default: it writes nonsense outside its 25 languages.
- Languages downloaded for translation belong to macOS: `downloaded_languages` reads the package names in `/System/Library/AssetsV2`. No app can remove them: the files are protected, and `translationd` refuses `_LTTranslator removeLanguages:` without `com.apple.private.translation` (tried on macOS 27.2). So “Remove…” explains and opens System Settings.
- The settings are tabs that are always in sight, after a list of further pages at the bottom of the first proved inconvenient.
- The first start copies `Application Support/Talky` to `Outloud` and never touches the old one; if copying fails, the app works in the old folder that time and tries again at the next start; the key and what the Swift app saved are read under the old identifier.
- The project's page on amikolabs.com (repository `sdh4114.github.io`) has a demo with its own small Whisper in the browser; it shares no code with the app.
- Made-up phrases (`TextCleanup.inventions`) are dropped when they are a whole stretch; only subtitle credits and the like are also dropped behind real words.
- Own models: multilingual Whisper or Parakeet TDT `.safetensors` (Mac), or any speech model transcribe-cpp can read as `.gguf`/`.bin`. Removing one added as a folder never touches the folder.
- Apple’s translator first, the assistant for pairs it doesn’t know, and the original text with a notice if both fail. Apple’s on-device model doesn’t know Azerbaijani: it returned Russian unchanged.
- The editor's keys go by key code, not menu shortcuts: single letters mustn't be taken from text fields, and must work in a Russian layout.
- Everything that ends the app asks `desk.settle()` first, which finishes a recording into the open sound; the Dock and logging out come through `applicationShouldTerminate`, added to tao's delegate (`sys::ask_before_ending`). Asking exports everything, whatever is selected.
- Sound recordings go straight to a WAV in the app's `Recordings` folder, so nothing is lost on a crash.
- Settings are saved as one JSON, read over the defaults, so a new setting needs only a default value.
- ⌥Space by default, the user’s choice; lone modifiers work too. Combinations go through Carbon hot keys, which need no permission.
- The words matter most: text goes to history before typing, and a failed style still types the plain text.
- Text is typed as key events (`Keystroke`) and stays off the clipboard unless the user chooses pasting or copying. A line break is ⇧↩, since ↩ would send a chat message. By itself only voice editing uses ⌘C, for apps that don’t share their selection, and it restores the clipboard.

- Text goes to the app that is in front when the recording ends, an answer to voice editing to the app where it began (`typist::is_still`). If another one comes to the front meanwhile, the text stays in History.
- A model chosen during a dictation or a file takes effect after it: `load_engine` keeps to `files.model()` and `dictation.model()`, and `Speech::transcribe` to the model it began with.
- The assistant's key is kept for each server's origin, so that changing the address never sends it elsewhere.
- Cantonese is asked for as Chinese in Whisper models that don't have it.
- A Whisper window with more text than fits (224 tokens with times) is split at a quiet moment and read again.
- Normalising measures the rendered sound, several tracks as their sum; a single track without its fader.
- Updates: `REPOSITORY` in `updates.rs`; “no release” (404) counts as up to date. A file is installed only with GitHub's SHA-256 and, on a Mac, a whole signature with our identifier. The app swaps itself by renaming, then restarts. In a trial `OUTLOUD_UPDATES` is the address to ask.
- A new text needs a line in every file of `assets/strings/`, or a test fails.
- “um” is only dropped in languages where it isn't a word (it is in German and Portuguese).

## Gotchas
- In a debug build TinyASR needs `cargo build -p outloud-tiny` too: the app looks for the program beside itself.
- `log` in zsh is a builtin: use `/usr/bin/log show`. The app’s own lines are of the kind “info”, which macOS soon forgets.
- MLX and ggml both define `gguf_get_key`; `.cargo/mac.cmake` renames ggml's. Without it reading a GGUF file crashes.
- An ordinary `exit` with a ggml model in memory aborts: leave through `app::leave`.
- WebKit stops drawing hidden or covered windows: the overlay is always on screen, transparent. Pictures from a trial are white while the screen is locked; read the page with the trial's `js` instead.
- A Dioxus component without props isn't redrawn by its parent: each one that reads state needs its own `use_topic`.
- Windows: `vulkan-1.dll` is loaded late, and `ggml::without_vulkan` turns Vulkan off where it's missing. C has its own copy of the environment there, which `std::env::set_var` doesn't reach.
- Windows: `scripts/windows.sh` builds ggml by itself, as the crate leaves out the `lib` Rust looks for. After updating transcribe-cpp delete `target/windows/ggml/ready`. Homebrew's `cargo` has no Windows library; the script uses rustup's.
- Vulkan in CrossOver goes through MoltenVK, where the models write nonsense: set `GGML_DISABLE_VULKAN=1` there.
- In a trial, models still live in the real Hugging Face cache: `use` with one that isn't there downloads it. Set `HF_HUB_CACHE` to a folder of your own.
- The Hugging Face cache is shared: revisions share blobs, so `store::delete_from` deletes only what no other link needs.
- Shortcuts can't be registered anew during a dictation (`IS_LATE`), or its key would never be let go.
- Ad hoc signing: `mac.sh` sets the requirement to the bundle identifier so that permissions should outlive a rebuild (not verified).
- `ExtAudioFileDispose` may report success on a full disk, so an exported file is read back before it replaces the old one.
- MLX compiles its shaders on first use, so the model is warmed at launch.
- Don't replace the app while it runs, except the way `updates.rs` does it: by renaming, then restarting at once.
- `sha2` has its `asm` feature on the Mac only; with it the Windows build fails.
- Speech levels are judged relative to the recording. Absolute thresholds dropped quiet voices.
- Time comparisons need alternating runs: Low Power Mode and other apps change the GPU's speed twofold.
