# TalkSpool

Push-to-talk dictation for Windows. Hold **Ctrl + Win**, speak, let go, and your words are pasted
wherever your cursor is. Speech is transcribed on your PC; audio never leaves it.

- **Dictation:** keeps a history and removes "um" and "uh". The Record button in the window adds to
  the history without pasting.
- **Floating button:** sits at the bottom of the screen. Click it to dictate hands-free, and click
  again to paste. You can turn it off in Settings.
- **Learns your words:** when you fix a misheard name or term right after dictating, it goes into
  your dictionary and is spelled right from then on.
- **Meetings:** transcribes your microphone and the sound of the call, in any app, without a bot
  joining. Writes a summary with action items and decisions, also on your PC. Tell people when you
  record them; in many places the law requires it.

## Status

Early preview. The installer, app launch and speech engine are checked on Windows automatically, but
the app has had little everyday use yet.
It needs about 700 MB of disk space and typically 1 GB of memory. No separate graphics card needed.
Meeting summaries are optional: they take another 3 GB of disk space, and about 4 GB of memory while
one is being written.

## Install

Download the `-setup.exe` file from [Releases](https://github.com/ManavShar/TalkSpool/releases) and
run it. The installer isn't signed, so Windows may warn about an unknown publisher: choose **More
info**, then **Run anyway**. The first launch offers to download the speech model (490 MB).

## Build it yourself

You need [Node.js](https://nodejs.org), [Rust](https://rustup.rs) and the
[Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) with
"Desktop development with C++".

    npm install
    npm run tauri dev      # run
    npm run tauri build    # make an installer in target/release/bundle/nsis

GitHub Actions builds and checks the installer on every push. Publishing a release
with a new tag such as `v0.4.0` attaches the installer to it a few minutes later; set the same version
in `src-tauri/tauri.conf.json` first.

## How it fits together

    hotkey.rs  ->  recorder.rs  ->  engine.rs  ->  text.rs  ->  paste.rs
    hold key       microphone       Parakeet       cleanup      Ctrl+V, restore clipboard

- `crates/core`: portable logic (hotkey rules, engine, model download, cleanup). `cargo test` runs on any OS.
- `src-tauri`: the Windows app. `dictation.rs` connects the steps, `hud.rs` is the floating bar,
  `store.rs` saves the history and dictionary.
- `src-tauri/src/meetings.rs` records meetings; `crates/core/src/meeting.rs` builds the transcript and
  `notes.rs` summarises it. `watch.rs` notices corrections; `learn.rs` decides which to remember.
- `src`: the React interface. `Deck.tsx` is the recorder, `Hud.tsx` the floating bar.

History, dictionary and the speech model live in `%LOCALAPPDATA%\app.talkspool.desktop`.

To add a speech model, implement `SpeechEngine` in `crates/core/src/engine.rs`.

## Known limits

- Learning needs apps that let screen readers read their text. Others, and very long documents, are
  skipped; there, use Correct in the history instead.
- Meetings tell you apart from everyone else, but not the others from each other. Wear headphones for
  the cleanest transcript.
- Your microphone is recorded in a meeting even while you're muted in the call.
- Can't paste into apps running as administrator, unless TalkSpool is too. Windows gives no error.
- One recording lasts at most 2 minutes.
- Parakeet handles 25 European languages. Others need a different engine.
- An unusual clipboard format (such as cells copied in Excel) may lose some formatting after a paste.

## Credits

Speech model: [NVIDIA Parakeet TDT 0.6B v3](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3)
(CC BY 4.0), run with [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx) (Apache 2.0).
Meeting summaries: [Qwen3.5 4B](https://huggingface.co/Qwen/Qwen3.5-4B) (Apache 2.0), run with
[llama.cpp](https://github.com/ggml-org/llama.cpp) (MIT). Voice detection:
[Silero VAD](https://github.com/snakers4/silero-vad) (MIT). Word list: [SCOWL](http://wordlist.aspell.net)
([license](crates/core/data/english-words.LICENSE.txt)).
Typeface: [Barlow](https://github.com/jpt/barlow) (OFL 1.1).

## License

[MIT](LICENSE) for the code in this repository. The speech model and typeface keep their own licenses.
