# STFU

Shows "You're too loud" on your screen when you're too loud. For Windows 10 and 11.

## Using it

1. Run `STFU.exe`. Windows may say it protected your PC, because the app isn't signed. Choose **More info**, then **Run anyway**.
2. Choose your microphone.
3. Click **Set by talking** and talk at your normal volume until the bar fills.

Closing the window leaves STFU running by the clock. Click its icon there for settings, or right-click it to pause or quit.

To hear the warning too, tick **Play a sound too**. **Add your own...** takes MP3, WAV, OGG, FLAC, M4A, AAC and MP4 files and uses their first 10 seconds. STFU keeps its own copy, so you can move or delete the original.

To put a picture behind the settings, click **Choose a background picture...**. It takes anything Windows can open, such as JPG, PNG, WebP and iPhone photos. The middle of the picture fills the window, and **Visibility** sets how strongly it shows. Moving pictures stay on their first frame.

Good to know:

- Play in **borderless** or **windowed fullscreen**. Exclusive fullscreen can cover the warning.
- Wear headphones. Voices from your speakers can count as yours.
- If you change your microphone's volume, set the limit again.
- Your voice is measured as it happens. It's never recorded, saved or sent anywhere.
- STFU updates itself. It looks for a new version on GitHub a few times a day, then restarts when its settings are closed and no warning is showing. Untick **Update automatically** to stop that.
- The warning is hidden from streams, recordings and screenshots on Windows 10 version 2004 and later.

Settings are kept in `%APPDATA%\STFU\settings.json`, added sounds in `%APPDATA%\STFU\sounds`, and the background in `%APPDATA%\STFU\background.png`.

## Building it

```
cargo test
cargo build --release
```

If linking fails with `LNK1104`, the folder's path is too long. Set `CARGO_TARGET_DIR` to a short one, such as `C:\t`.

For testing without a microphone:

- `stfu --simulate talk.wav` plays a 16-bit recording in place of the microphone.
- `--settings-file test.json` leaves your own settings alone.
- `--capturable` lets screenshots show the warning.
- `--updates-from http://localhost:8000/latest.json` looks for updates there.
- `cargo run --example analyze -- normal.wav loud.wav` shows how loud recordings must be to count.
- `cargo run --example preview -- folder` saves the warning and icons as images.

## Releasing it

Raise `version` in `Cargo.toml`, then run this. It tests, builds and publishes to the public [stfu-downloads](https://github.com/SoraPlays1/stfu-downloads) repository, where every installed copy finds it within a few hours.

```
.\release.ps1 -Notes "What changed"
```

`-Prepare` stops before publishing and leaves the files in `dist`.

[CONTEXT.md](CONTEXT.md) defines the words used in the code, and [docs/adr](docs/adr) explains the bigger decisions.
