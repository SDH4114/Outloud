# Talky

Dictation and transcription for macOS that runs entirely on your Mac. Hold a key, talk, and the text appears in the app you're in. Drop in a video or audio file and get its transcript.

![A transcript with times](docs/images/transcript.png)

![Models compared](docs/images/models.png)

![The sound editor](docs/images/sound.png)

## What it does

- **Dictation in any app.** The words show up on screen while you talk; the final text is typed when you let go. Words borrowed from another language keep their own spelling.
- **Any language Whisper knows**, told from the speech itself, also when you switch between sentences.
- **Video and audio files**: MP4, MOV, MP3, WAV, M4A, FLAC and more; MKV and WebM with ffmpeg. Transcripts have times, export to TXT, SRT and VTT, and lead back to the original file.
- **Sound editor.** Open any video or audio file just to listen, or record the microphone without turning it into text. Record over a piece that went wrong, or add to it: by voice or from a file, anywhere or at the end. Cut, paste, fade, even out the volume, shorten long pauses, all with the keyboard if you like. The original file never changes; export to M4A, WAV, FLAC or (with ffmpeg) MP3.
- **Translation.** Speak one language, get another typed. Done by Apple's translator on this Mac; languages it doesn't know need an assistant that does.
- **Models**: Whisper in seven sizes and NVIDIA's Parakeet, with their accuracy and speed compared, or bring your own: a folder, or a Hugging Face repository.
- **Voice inbox.** A second shortcut adds a thought to today's note in a folder of your choice, such as an Obsidian vault.
- **Editing by voice.** Select text, say what to change.
- **Your words.** Names you add, and names of files and functions from the project you're in, are spelled right.
- **Snippets**: say "my address", get the address.
- **Styles**: a different way of writing in each app.
- **Out of the way**: close the window (⌘W) and Talky stays in the menu bar only; ⌘Q quits.
- **History**, searchable and only on this Mac: the last 10 dictations and 10 files, or as many as you like. Each can be named, exported, copied or deleted by itself.

Editing by voice, styles and some translations need a language model: Apple's on-device one, or any server with an OpenAI-style API. They are off until you choose one. Speech recognition never leaves the Mac.

## Requirements

- A Mac with Apple silicon, macOS 26 or later.
- To build: Xcode 26 or later with the Metal toolchain (`xcodebuild -downloadComponent MetalToolchain`).
- Optional: `brew install ffmpeg` for MKV, WebM and other formats macOS can't read, and for exporting MP3.

## Build and install

```sh
scripts/app.sh                      # builds dist/Talky.app
cp -R dist/Talky.app /Applications/
open /Applications/Talky.app
```

On first launch Talky asks for two permissions and downloads the speech model (466 MB):

- **Microphone**, to hear you.
- **Accessibility**, to type the text for you and to notice a lone modifier key.

Without a signing certificate the app is signed ad hoc, and macOS may ask for both permissions again after a rebuild. If you have one, set `TALKY_IDENTITY` to its name when building.

## Use

| | |
|---|---|
| Dictate | hold ⌥Space, or tap it to talk hands-free and tap again to finish |
| Add to the inbox | right ⌥, once a folder is chosen |
| Edit selected text | ⌃⌥Space |
| Cancel | Escape |

In the sound editor: Space plays, dragging selects, ⌫ deletes, T keeps only the selection, P shortens pauses, N evens out the volume, R records over the selection or at the playhead, ⇧R at the end, A adds a file, ⌘Z undoes, ⌘S exports. H lists the rest. Letters work with any keyboard layout. Recordings can be renamed, and are kept in `~/Library/Application Support/Talky/Recordings`.

Everything else is under Settings: the shortcut, languages and history first, the rest one step further. The interface is in English or Russian.

Languages downloaded for translation are macOS's own files, shared by all apps. Settings › Languages lists them with their size, shows them in the Finder and opens System Settings, where they can be removed.

Your own model must be a multilingual Whisper or a Parakeet TDT with `.safetensors` files. `.gguf` and `.bin` files, and streaming Parakeet models, don't work.

NVIDIA's Parakeet is about seven times faster than Whisper Turbo, but knows only 25 European languages (v3) or English (v2, 110M), and can't be given your own words as a hint.

## Development

```sh
swift test --package-path Core      # logic, in seconds
scripts/build.sh talky-cli         # command-line tool for transcribing and benchmarks
```

How the code is laid out, how to test the engine and how to try the app without a microphone: [AGENTS.md](AGENTS.md). Speed and accuracy: [docs/benchmarks.md](docs/benchmarks.md).

## Thanks

The Parakeet models are NVIDIA's, under CC BY 4.0; Parakeet Ultra is Moondream's version of v3. The Swift port was written after [parakeet-mlx](https://github.com/senstella/parakeet-mlx) by senstella (Apache 2.0).

## License

[MIT](LICENSE)
