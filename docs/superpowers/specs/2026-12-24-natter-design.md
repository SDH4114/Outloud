# Natter: design

## Intent
A personal, on-device dictation app for one Mac (M3 Pro, 18 GB). Press a key, talk, see the words as they are recognised, get clean text in the current app. Drop in a video or audio file, get its text. Speed is the reason it exists.

Written from scratch. `hand/` holds a third-party app kept only as a reference for behaviour; it is git-ignored and no code is taken from it.

## Goals
1. MLX speech recognition, chosen and tuned by measurement on real recordings.
2. Live text while recording, with any model, in whatever language is being spoken.
3. Files: any video or audio in, text out, with timestamps, TXT/SRT export and "copy all".
4. Voice editing of selected text, snippets, a writing style per app.
5. Project dictionary: names from the open repository steer recognition.
6. Voice inbox: a second shortcut sends a thought to today's Obsidian note.
7. A new, good-looking native interface.

## Non-goals
Windows/Linux, accounts, cloud sync, telemetry, auto-update, App Store sandboxing.

## Anti-goals
- Audio leaving the Mac. Recognition is always local.
- Lost words: a failed paste still leaves the text in History.
- A clobbered clipboard after pasting.
- Live preview that slows down the final result.

## Constraints
- macOS 26 or later, Apple Silicon, Swift 6, SwiftUI + AppKit.
- MLX shaders need Xcode's Metal toolchain, so the app is built with `xcodebuild`, not `swift build`.
- No Developer ID certificate on this Mac: builds are signed ad hoc.

## Approaches
- **Native Swift + MLX Swift (picked).** MLX runs in-process, AVFoundation decodes video, real system materials. Costs: Mac only.
- Tauri/Rust like the reference: cross-platform, but MLX needs a separate helper and the UI is a web view.
- Python + mlx-whisper: quickest to a demo, but a slow start, heavy packaging and a weak UI.

Whisper decoding is our own code on MLX Swift. The existing Swift package detects no language and takes no prompt, and both are needed (goals 2 and 5).

## How it behaves
- **Dictation:** hold or tap the shortcut (default right ⌘, configurable). A glass capsule near the bottom of the screen shows the level and the live text. Stretches are decoded for good at pauses, so on release only the tail is left; the final text is pasted; the old clipboard comes back.
- **Language:** detected from the audio for each phrase. Settings can narrow it to languages the user speaks.
- **Files:** drop on the window or the Dock icon, or pick. Progress, then a transcript with timestamps.
- **Styles and voice editing** need a language model: Apple's on-device one or an OpenAI-compatible server. Off until configured. Everything else works without one.
- **History** is kept on disk, searchable, and never trimmed silently.

## Left to the builder
File layout, exact visuals, animation, storage format.
