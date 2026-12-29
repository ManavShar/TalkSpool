# TalkSpool

Push-to-talk dictation for Windows. Hold **Ctrl + Win**, speak, let go, and your words are pasted
wherever your cursor is. Speech is transcribed on your PC; audio never leaves it.

It keeps a history, fixes names and terms from your dictionary, and removes "um" and "uh". The
Record button in the window adds to the history without pasting.

## Status

Early preview. The installer, app launch and speech engine are checked on Windows automatically, but
the app has had little everyday use yet.
It needs about 700 MB of disk space and typically 1 GB of memory. No separate graphics card needed.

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
with a new tag such as `v0.2.0` attaches the installer to it a few minutes later; set the same version
in `src-tauri/tauri.conf.json` first.

## How it fits together

    hotkey.rs  ->  recorder.rs  ->  engine.rs  ->  text.rs  ->  paste.rs
    hold key       microphone       Parakeet       cleanup      Ctrl+V, restore clipboard

- `crates/core`: portable logic (hotkey rules, engine, model download, cleanup). `cargo test` runs on any OS.
- `src-tauri`: the Windows app. `dictation.rs` connects the steps, `hud.rs` is the recording pill,
  `store.rs` saves the history and dictionary.
- `src`: the React interface. `Deck.tsx` is the recorder, `Hud.tsx` the pill.

History, dictionary and the speech model live in `%LOCALAPPDATA%\app.talkspool.desktop`.

To add a speech model, implement `SpeechEngine` in `crates/core/src/engine.rs`.

## Known limits

- Can't paste into apps running as administrator, unless TalkSpool is too. Windows gives no error.
- One recording lasts at most 2 minutes.
- Parakeet handles 25 European languages. Others need a different engine.
- An unusual clipboard format (such as cells copied in Excel) may lose some formatting after a paste.

## Credits

Speech model: [NVIDIA Parakeet TDT 0.6B v3](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3)
(CC BY 4.0), run with [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx) (Apache 2.0).
Typeface: [Barlow](https://github.com/jpt/barlow) (OFL 1.1).

## License

[MIT](LICENSE) for the code in this repository. The speech model and typeface keep their own licenses.
