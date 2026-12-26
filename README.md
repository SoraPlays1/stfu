# STFU

Shows "You're too loud" on your screen when you're too loud. For Windows 10 and 11.

## Using it

1. Run `STFU.exe`. Windows may say it protected your PC, because the app isn't signed. Choose **More info**, then **Run anyway**.
2. Choose your microphone.
3. Click **Set by talking** and talk at your normal volume until the bar fills.

Closing the window leaves STFU running by the clock. Click its icon there for settings, or right-click it to pause or quit.

Good to know:

- Play in **borderless** or **windowed fullscreen**. Exclusive fullscreen can cover the warning.
- Wear headphones. Voices from your speakers can count as yours.
- If you change your microphone's volume, set the limit again.
- Your voice is measured as it happens. It's never recorded, saved or sent anywhere.
- The warning is hidden from streams, recordings and screenshots on Windows 10 version 2004 and later.

Settings are kept in `%APPDATA%\STFU\settings.json`.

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
- `cargo run --example analyze -- normal.wav loud.wav` shows how loud recordings must be to count.
- `cargo run --example preview -- folder` saves the warning and icons as images.

[CONTEXT.md](CONTEXT.md) defines the words used in the code, and [docs/adr](docs/adr) explains the bigger decisions.
