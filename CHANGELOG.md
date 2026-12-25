# Changelog

## 0.3.1

- Voice clean-up did not run when the settings file was given as a bare file name (`--config my.toml`); the recording was made without it, with a warning. It now runs.

## 0.3.0

- **A new look.** One window with three places, Record, Recordings and Settings, in light or dark to match the system.
- **Choose which inputs to record,** for example only input 1 of a two-input interface, or inputs 3 and 4 of a mixing desk (`input_channels`).
- **The level meter works before you record,** while the page is open, so you can see the microphone is live (`monitor`). If the input cannot be opened, the page says why.
- **Play, download and delete recordings** in the page, and over the API with `GET` and `DELETE /recordings/<name>`.
- **Name a recording when starting it:** `/start?name=sermon-{date}`.
- **Webhook events:** `recording_started`, `recording_finished` and `recording_failed`, with `webhook_events` to choose among them. A recording that fails now sends `recording_failed`; before, it sent `recording_finished` with `"reason": "error"`.
- **Open at sign-in** (desktop app): a setting, `start_at_login`. VivaVox opens in the tray without its window.
- **The tray icon shows a red dot while recording,** and its menu offers only what applies.
- A microphone with one input is now recorded when stereo is asked for; before, the recording would not start.
- A device that cannot do the chosen sample rate is now recorded at the nearest rate it can do and converted; before, the recording would not start.
- A recording whose device stops working is now closed and kept; before, VivaVox went on saying it was recording.
- The webhook for a recording stopped by VivaVox closing is now sent before the program ends.

## 0.2.0

- **Voice clean-up,** off unless turned on (`voice_cleanup`): cuts rumble and background noise, evens out the voice and holds back peaks, while recording. The untouched recording is kept beside the cleaned one unless `keep_raw` is turned off.

## 0.1.0

- The first release: recording to WAV, FLAC or MP3; the HTTP API and web page; the desktop app with a tray icon; running headless; a webhook when a recording finishes; one installer per system.
