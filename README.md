# Natter

Dictation and transcription for macOS that runs entirely on your Mac. Hold a key, talk, and the text appears in the app you're in. Drop in a video or audio file and get its transcript.

![A transcript with times](docs/images/transcript.png)

## What it does

- **Dictation in any app.** The words show up on screen while you talk; the final text is typed when you let go.
- **Any language Whisper knows**, told from the speech itself, also when you switch between sentences.
- **Video and audio files**: MP4, MOV, MP3, WAV, M4A, FLAC and more; MKV and WebM with ffmpeg. Transcripts have times, export to TXT, SRT and VTT, and lead back to the original file.
- **Models**: five to choose from, with accuracy, speed and size measured for each.
- **Voice inbox.** A second shortcut adds a thought to today's note in a folder of your choice, such as an Obsidian vault.
- **Editing by voice.** Select text, say what to change.
- **Your words.** Names you add, and names of files and functions from the project you're in, are spelled right.
- **Snippets**: say "my address", get the address.
- **Styles**: a different way of writing in each app.
- **History** of everything said, searchable, kept on this Mac.

Editing by voice and styles need a language model: Apple's on-device one, or any server with an OpenAI-style API. They are off until you choose one. Speech recognition never leaves the Mac.

## Requirements

- A Mac with Apple silicon, macOS 26 or later.
- To build: Xcode 26 or later with the Metal toolchain (`xcodebuild -downloadComponent MetalToolchain`).
- Optional: `brew install ffmpeg` for MKV, WebM and other formats macOS can't read.

## Build and install

```sh
scripts/app.sh                      # builds dist/Natter.app
cp -R dist/Natter.app /Applications/
open /Applications/Natter.app
```

On first launch Natter asks for two permissions and downloads the speech model (466 MB):

- **Microphone**, to hear you.
- **Accessibility**, to type the text for you and to notice a lone modifier key.

Without a signing certificate the app is signed ad hoc, and macOS may ask for both permissions again after a rebuild. If you have one, set `NATTER_IDENTITY` to its name when building.

## Use

| | |
|---|---|
| Dictate | hold ⌥Space, or tap it twice to talk hands-free |
| Add to the inbox | right ⌥, once a folder is chosen |
| Edit selected text | ⌃⌥Space |
| Cancel | Escape |

Models are in the main window; shortcuts, languages and the rest are in Settings.

## Development

```sh
swift test --package-path Core      # logic, in seconds
scripts/build.sh natter-cli         # command-line tool for transcribing and benchmarks
```

How the code is laid out, how to test the engine and how to try the app without a microphone: [AGENTS.md](AGENTS.md). Speed and accuracy: [docs/benchmarks.md](docs/benchmarks.md).

## License

[MIT](LICENSE)
