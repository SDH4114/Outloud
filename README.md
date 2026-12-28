# Outloud

Dictation and transcription for macOS and Windows that runs entirely on your computer. Hold a key, talk, and the text appears in the app you're in. Drop in a video or audio file and get its transcript.

![A transcript with times](docs/images/transcript.png)

![Models compared](docs/images/models.png)

![The sound editor](docs/images/sound.png)

## What it does

- **Dictation in any app.** The words show up on screen while you talk; the final text is typed when you let go. Words borrowed from another language keep their own spelling.
- **Any language Whisper knows**, told from the speech itself, also when you switch between sentences.
- **Video and audio files**: MP4, MOV, MP3, WAV, M4A, FLAC and more; MKV and WebM with ffmpeg. Transcripts have times, export to TXT, SRT and VTT, and lead back to the original file.
- **Sound editor.** Open any video or audio file just to listen, or record the microphone without turning it into text. Put as many sounds as you like on their own tracks: split clips, drag them along or to another track, trim and fade them by their edges, set each track's volume and side, mute it or hear it alone, and record on a new track while the others play. Record over a piece that went wrong, or add to it: by voice or from a file, anywhere or at the end. Cut, paste, fade, even out the volume, shorten long pauses, all with the keyboard if you like. The original file never changes; export to M4A, WAV, FLAC or (with ffmpeg) MP3.
- **Translation.** Speak one language, get another typed. On a Mac it's done by Apple's translator; other languages, and Windows, need an assistant.
- **Models**: Whisper, NVIDIA's Parakeet, GigaAM, Cohere Transcribe, Qwen3-ASR and Telegram's TinyASR, with their accuracy and speed compared, or bring your own: a file, a folder, or a Hugging Face repository.
- **Voice inbox.** A second shortcut adds a thought to today's note in a folder of your choice, such as an Obsidian vault.
- **Editing by voice.** Select text, say what to change.
- **Your words.** Names you add, and names of files and functions from the project you're in, are spelled right.
- **Snippets**: say "my address", get the address.
- **Styles**: a different way of writing in each app.
- **Out of the way**: close the window (⌘W) and Outloud stays in the menu bar only; ⌘Q quits.
- **Updates**: Outloud looks for a newer version on GitHub, and asks before installing it. This can be turned off in Settings › App.
- **History**, searchable and only on this Mac: the last 10 dictations and 10 files, or as many as you like. Each can be named, exported, copied or deleted by itself.

Editing by voice, styles and some translations need a language model: Apple's on-device one on a Mac, or any server with an OpenAI-style API. They are off until you choose one. Speech recognition never leaves the computer.

## Requirements

- **Mac**: Apple silicon, macOS 26 or later.
- **Windows**: 64-bit Windows 10 or 11 and a processor with AVX2 (2013 or later). Windows 10 may need [WebView2](https://developer.microsoft.com/microsoft-edge/webview2/); Outloud says so if it does. A graphics card with Vulkan makes it faster. The Windows version hasn't been tried on a real Windows computer yet.
- Optional: ffmpeg for MKV, WebM and other formats, and for exporting MP3; on Windows also for M4A and FLAC.

## Install

Take the zip for your system from the [latest release](https://github.com/SDH4114/Outloud/releases/latest) and unpack it.

- **Mac**: move `Outloud.app` to Applications. It isn't notarized by Apple, so macOS refuses it the first time: open System Settings › Privacy & Security and choose Open Anyway.
- **Windows**: start `Outloud.exe` from any folder. It isn't signed, so Windows will warn about an unknown publisher.

## Build

You need [Rust](https://rustup.rs), CMake and, for the Mac app, Xcode 26 with the Metal toolchain (`xcodebuild -downloadComponent MetalToolchain`).

```sh
scripts/mac.sh                      # builds dist/mac/Outloud.app
cp -R dist/mac/Outloud.app /Applications/
open /Applications/Outloud.app
```

The Windows version is built on a Mac too:

```sh
brew install mingw-w64 cmake shaderc vulkan-headers spirv-headers rustup
rustup toolchain install stable && rustup target add x86_64-pc-windows-gnu
scripts/windows.sh                  # builds dist/Outloud-1.1.0-windows.zip
```

## First launch

If you used it under its earlier name, Talky, quit that first: Outloud copies its history, settings and recordings on the first launch and leaves the old ones alone. Delete Talky when you no longer need it.

On first launch Outloud downloads the speech model (about 500 MB), and on a Mac asks for two permissions:

- **Microphone**, to hear you.
- **Accessibility**, to type the text for you and to notice a lone modifier key.

Without a signing certificate the app is signed ad hoc, and macOS may ask for both permissions again after a rebuild. If you have one, set `OUTLOUD_IDENTITY` to its name when building.

## Use

| | |
|---|---|
| Dictate | hold ⌥Space, or tap it to talk hands-free and tap again to finish |
| Add to the inbox | right ⌥, once a folder is chosen |
| Edit selected text | ⌃⌥Space |
| Cancel | Escape |

In the sound editor: drag a clip by its name to move it, or below the name to select time. Space plays, S splits, ⌫ deletes and closes the gap, ⇧⌫ leaves it, ⌘T adds a track, ⌥R records on a new one, T keeps only the selection, P shortens pauses, N evens out the volume, R records over the selection or at the playhead, ⇧R at the end, A adds a file, ⌘Z undoes, ⌘S exports. H lists the rest. Letters work with any keyboard layout. Recordings can be renamed, and are kept in `~/Library/Application Support/Outloud/Recordings`, on Windows in `%LOCALAPPDATA%\Outloud\Recordings`.

Everything else is under Settings, in tabs: General, Text, While you talk, Shortcuts, Assistant and App. The interface speaks Azerbaijani, Chinese (simplified), English, French, German, Japanese, Portuguese (Brazil), Russian, Spanish and Turkish.

Languages downloaded for translation are macOS's own files, shared by all apps. Settings › General lists them with their size, shows them in the Finder and opens System Settings, where they can be removed.

Your own model can be a `.gguf` or whisper.cpp `.bin` file with a speech model, and on a Mac also a folder with a multilingual Whisper or a Parakeet TDT for MLX (`.safetensors`).

Whisper Turbo knows the most languages. Parakeet is several times faster, for 25 European languages. GigaAM Multilingual is fast too and was the most accurate in Azerbaijani by far, for 21 languages. TinyASR is the smallest: 75 languages, about 35 MB for each group of them that you speak. The [measurements](docs/benchmarks.md) say more.

## Publish a version

Outloud looks at the latest release of the GitHub repository named in `crates/app/src/updates.rs`. Raise `version` in `Cargo.toml`, run `scripts/mac.sh` and `scripts/windows.sh`, and attach `dist/Outloud-<version>-mac.zip` and `dist/Outloud-<version>-windows.zip` to a release tagged `v<version>`. The repository has to be public.

## Development

```sh
cargo test --workspace
cargo run --release -p outloud-cli    # command-line tool for transcribing and benchmarks
```

The earlier version in Swift (0.5) is still in `Core/`, `Sources/` and `Resources/`.

How the code is laid out, how to test the engine and how to try the app without a microphone: [AGENTS.md](AGENTS.md). Speed and accuracy: [docs/benchmarks.md](docs/benchmarks.md).

## Thanks

The Parakeet models are NVIDIA's, under CC BY 4.0; Parakeet Ultra is Moondream's version of v3. GGUF models run on [transcribe-cpp](https://crates.io/crates/transcribe-cpp). The MLX port was written after [parakeet-mlx](https://github.com/senstella/parakeet-mlx) by senstella (Apache 2.0). [TinyASR](https://github.com/dkaraush/tinyasr) and its models are Telegram's.

## License

[MIT](LICENSE), except `outloud-tiny` (`crates/tiny/`), the separate program that runs TinyASR: it is under the [GPL 3.0 or later](crates/tiny/LICENSE), as TinyASR is.
