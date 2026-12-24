<p align="center">
  <img src="docs/images/banner.png" alt="VivaVox: a simple audio recorder with an HTTP API" width="800">
</p>

# VivaVox

VivaVox is a small, free audio recorder from [Sola Fide](https://solafide.dev). It records from an audio input, saves the recording as WAV, FLAC or MP3, and hosts an HTTP API and a small web page, so a person or another program can start and stop recordings. It runs on Windows, macOS and Linux, either as a desktop app with a window and tray icon, or headless from the command line.

Its main purpose is to be a simple recorder that other software can drive. One example is [FreeShow](https://freeshow.app), which can send a web request when a slide is shown, so the first slide of a sermon can start the recording and the next item can stop it. See [docs/freeshow.md](docs/freeshow.md). It ships separately from [ChurchKit](https://github.com/solafide-dev/church-kit), and can be used alongside it, for example by having ChurchKit watch the recordings folder or receive the webhook.

The name comes from Luther's *viva vox evangelii*, "the living voice of the gospel".

## What it can do

- Record from any input device the system offers, in mono or stereo, at a chosen sample rate.
- Save as WAV, FLAC or MP3, with a file name built from the date and time.
- Clean up the voice as it records, if you turn that on, and keep the raw recording beside it (see [Voice clean-up](#voice-clean-up)).
- Start and stop from the web page, the tray menu, or the HTTP API. Starting while already recording, and stopping while idle, do nothing, so a repeated request is harmless.
- Stop by itself after a maximum length, and refuse to start when the disk is nearly full.
- Keep a recording usable if the computer loses power or the program is killed (see [If a recording is interrupted](#if-a-recording-is-interrupted)).
- Show a live level meter in the web page.
- Keep its settings in one TOML file, which the web page and the API can both change.
- Call a webhook when a recording finishes.
- Require an API token, if one is set.

## Screenshots

The web page, which is the same in the desktop app and in a browser when VivaVox runs headless.

| Idle | Recording |
| --- | --- |
| ![The VivaVox web page while idle, with the input device, earlier recordings and settings](docs/images/screenshot-idle.png) | ![The VivaVox web page while recording, showing the elapsed time and the live level meter](docs/images/screenshot-recording.png) |

The settings editor in the web page. The same settings can be changed in `config.toml` or through the API.

![The settings editor in the VivaVox web page](docs/images/screenshot-settings.png)

## Download

Downloads are on the [Releases page](https://github.com/solafide-dev/vivavox/releases). There is one installer per system, and it installs everything: the desktop app (window and tray icon), the command-line program for running headless, and ffmpeg. You do not choose between versions, and there is nothing else to install.

| System | Download |
| --- | --- |
| Windows | `.msi` or `-setup.exe` |
| macOS, Apple silicon | `..._aarch64.dmg` |
| macOS, Intel | `..._x64.dmg` |
| Linux | `.deb`, `.AppImage` or `.rpm` |

The builds are not code-signed yet, so the system may warn you the first time:

- **Windows:** SmartScreen may say "Windows protected your PC". Choose **More info**, then **Run anyway**.
- **macOS:** if Gatekeeper says the app cannot be opened because it is from an unidentified developer, right-click (or Control-click) the app and choose **Open**, then **Open** again. Or open **System Settings > Privacy & Security** and choose **Open Anyway**.

On Linux, install the `.deb` with `sudo apt install ./VivaVox_*.deb` (or the `.rpm` with your package manager). For the AppImage, make it executable first (`chmod +x VivaVox*.AppImage`). The desktop app needs WebKitGTK 4.1, which most desktops already have; the `.deb` and `.rpm` install it if needed.

## Run

**Desktop app.** Open VivaVox. It lives in the system tray (menu bar on macOS), with Open VivaVox, Start recording, Stop recording and Quit, and shows the web page in a window. Closing the window hides it to the tray; recording and the API carry on. Quit from the tray.

**Headless.** The same install includes the command-line program `vivavox`, which runs the recorder, the API and the web page without a window or tray. Use it on a machine with no desktop, from a service, or over SSH.

| System | Where the command-line program is |
| --- | --- |
| Windows | `vivavox.exe` in the install folder (`%LOCALAPPDATA%\VivaVox` by default). The installer adds that folder to your PATH, so `vivavox` works in a new terminal. The desktop app is `vivavox-app.exe` in the same folder. |
| macOS | `/Applications/VivaVox.app/Contents/MacOS/vivavox`. To call it as `vivavox`, add an optional link: `sudo ln -s /Applications/VivaVox.app/Contents/MacOS/vivavox /usr/local/bin/vivavox`. |
| Linux, `.deb` or `.rpm` | `/usr/bin/vivavox`. The desktop app is `/usr/bin/vivavox-app`. |
| Linux, AppImage | Inside the AppImage, beside the app. Run the AppImage itself with `--headless`, or extract it with `./VivaVox*.AppImage --appimage-extract` and run `squashfs-root/usr/bin/vivavox`. |

```
vivavox --headless
```

It prints the address it listens on, `http://127.0.0.1:5111/` by default. Open that address in a browser for the same page the desktop app shows, or use the API.

The desktop app also runs headless by itself when it is started with `--headless`, or on Linux when there is no display (`DISPLAY` and `WAYLAND_DISPLAY` both unset), so it does not fail on a machine without a desktop.

Other commands:

| Command | What it does |
| --- | --- |
| `vivavox devices` | Lists input devices |
| `vivavox config-path` | Prints where the config file is |
| `vivavox show-config` | Prints the config, creating it with defaults if it does not exist |
| `--config <file>` | Uses another config file |
| `--fake-audio` | Records a generated tone instead of a real input, for trying it without a sound card |

### Run at startup

- **Windows:** put a shortcut to VivaVox in the Startup folder (`Win+R`, `shell:startup`).
- **macOS:** add it under System Settings > General > Login Items.
- **Linux:** add it to your desktop's startup applications, or write a systemd user service that runs `vivavox --headless`.

## Configuration

The config file is `config.toml` in the system's config folder for VivaVox:

| System | Location |
| --- | --- |
| Windows | `%APPDATA%\solafide\VivaVox\config\config.toml` |
| macOS | `~/Library/Application Support/dev.solafide.VivaVox/config.toml` |
| Linux | `~/.config/vivavox/config.toml` |

`VIVAVOX_CONFIG_DIR` changes the folder, and `--config` picks a file directly. The file is created with defaults the first time VivaVox runs.

| Key | Default | Meaning |
| --- | --- | --- |
| `device` | `""` | Input device name, as listed by `vivavox devices` or `GET /devices`. Empty means the system default. |
| `channels` | `2` | `1` (mono) or `2` (stereo). |
| `sample_rate` | `48000` | In Hz, 8000 to 192000. The device must support it. |
| `format` | `"wav"` | `"wav"`, `"flac"` or `"mp3"`. |
| `mp3_bitrate_kbps` | `192` | MP3 bit rate: 64, 96, 128, 160, 192, 224, 256 or 320. |
| `voice_cleanup` | `false` | Clean up the voice while recording. See [Voice clean-up](#voice-clean-up). |
| `keep_raw` | `true` | With `voice_cleanup` on, also keep the untouched recording, as `<name>-raw`. Does nothing when `voice_cleanup` is off. |
| `output_dir` | Music folder, `VivaVox` subfolder | Where recordings are saved. |
| `filename_pattern` | `"{date}-{time}"` | File name without extension. `{date}` is `YYYY-MM-DD`, `{time}` is `HH-MM-SS`, `{datetime}` is both. If the name is taken, `-2`, `-3` and so on are added. |
| `max_minutes` | `180` | Stop automatically after this many minutes. `0` means no limit. |
| `min_free_mb` | `500` | Refuse to start if less than this much disk space is free. |
| `bind` | `"127.0.0.1:5111"` | Address and port for the API and web page. Use `"0.0.0.0:5111"` to allow other computers on the network, and set a token if you do. Takes effect after a restart. |
| `token` | `""` | If set, every API call must send this token. |
| `webhook_url` | `""` | If set, VivaVox sends a JSON POST here when a recording finishes. |
| `ffmpeg_path` | `""` | Where ffmpeg is. Empty means: beside the VivaVox program, then on `PATH`. |

Unknown keys are refused, so a typo is reported rather than ignored. Changes made in the web page or through the API are saved back to this file. If you edit the file by hand while VivaVox is running, restart it.

## Voice clean-up

Voice clean-up is off unless you turn it on, with **Clean up the voice** in the settings or `voice_cleanup = true`. It is meant for speech, and it will spoil music: leave it off if you record singing. While recording, it:

1. cuts rumble below the voice (under 80 Hz);
2. takes out steady background noise, such as fans and hiss, with [RNNoise](https://jmvalin.ca/demo/rnnoise/);
3. gently evens out loud and quiet passages;
4. holds back sudden peaks so they do not distort.

It does not make the recording louder, and it can come out a little quieter; set the loudness when you prepare the recording for publishing.

The cleaned recording has the usual name, for example `2026-12-20-10-30-00.wav`. Unless you set `keep_raw = false`, the untouched recording is saved beside it as `2026-12-20-10-30-00-raw.wav`, in the same format, so you can go back to it if the clean-up does not sound right. Two files take twice the space: in stereo WAV at 48 kHz, about 1.4 GB an hour instead of 0.7 GB. A program that watches the recordings folder will see both files, and should skip names ending in `-raw`.

If the clean-up cannot run, for example because `ffmpeg_path` points to an ffmpeg without the filters it needs, VivaVox records without it and shows a warning, so the recording is not lost.

## API

All responses are JSON. If `token` is set, send it as `Authorization: Bearer <token>` or as `?token=<token>`.

| Request | What it does |
| --- | --- |
| `GET /status` | The current state: `state` (`idle` or `recording`), `recording`, `file`, `started_at`, `elapsed_seconds`, `level` (0 to 1), `device`, `format`, `last_recording`, `last_error`. |
| `POST /start` or `GET /start` | Starts recording. If already recording, does nothing. Returns `{"started": true/false, "status": {...}}`. `409` if it cannot start (no device, disk nearly full, ffmpeg missing). |
| `POST /stop` or `GET /stop` | Stops recording and finishes the file. If idle, does nothing. Returns `{"stopped": true/false, "recording": {...} or null, "status": {...}}`. |
| `GET /devices` | `{"devices": [{"name", "is_default", "channels", "sample_rates"}]}` |
| `GET /recordings` | `{"recordings": [{"name", "path", "size_bytes", "modified", "partial"}]}`, newest first. |
| `GET /config` | The config, plus `config_path`. |
| `PATCH /config` | Changes only the fields sent, for example `{"format": "mp3"}`. |
| `PUT /config` | Replaces the config; fields left out go back to their defaults. |
| `WS /events` | A websocket. Sends `{"type": "state", "status": {...}}` on connect and whenever recording starts or stops, `{"type": "level", "level": 0.42}` about ten times a second while recording, and `{"type": "finished", "recording": {...}}`. |
| `GET /` | The web page. |

A config change that is not valid returns `422` with a list of `problems`. A missing or wrong token returns `401`.

Examples:

```
curl http://127.0.0.1:5111/start
curl http://127.0.0.1:5111/status
curl http://127.0.0.1:5111/stop
curl -X PATCH http://127.0.0.1:5111/config -H "Content-Type: application/json" -d '{"format": "flac"}'
```

**Webhook.** When `webhook_url` is set, VivaVox posts:

```json
{
  "event": "recording_finished",
  "recording": {
    "path": "...",
    "name": "2026-12-20-10-30-00.wav",
    "format": "wav",
    "started_at": "...",
    "finished_at": "...",
    "duration_seconds": 2410.3,
    "size_bytes": 463000000,
    "reason": "requested",
    "error": null,
    "voice_cleanup": false,
    "raw_path": null,
    "warning": null
  }
}
```

`reason` is `requested`, `max_length`, `shutdown` or `error`. `voice_cleanup` says whether the file at `path` was cleaned up, `raw_path` is the raw recording if one was kept, and `warning` says why the clean-up was skipped, if it was. `POST /stop` returns the same `recording`.

## If a recording is interrupted

While recording, the file is written as `<name>.part.<ext>` and renamed to `<name>.<ext>` when the recording stops. A raw recording kept by the voice clean-up is treated the same way.

- If VivaVox itself is killed or crashes, ffmpeg sees its input close and finishes the file normally.
- If the computer loses power, or ffmpeg is killed, the `.part` file is left behind. The next time VivaVox starts, it repairs the file and renames it. WAV files have their header sizes fixed from the file's length; FLAC and MP3 are made of separate frames, so a cut-off file still plays up to where it ends.

WAV is the default because it is the simplest to recover.

## Build from source

You need Rust (stable) and, for the desktop app, the [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/) for your system.

```
git clone https://github.com/solafide-dev/vivavox
cd vivavox
scripts/fetch-ffmpeg.sh x86_64-unknown-linux-gnu        # the bundled ffmpeg, for your target
scripts/bundle-cli.sh x86_64-unknown-linux-gnu          # the command-line program the installers carry
cargo tauri build                                      # desktop app and installers
```

Run the tests with `cargo test --workspace`. They use a generated tone, so no sound card is needed, and `ffprobe` to check the files.

## License

VivaVox is MIT licensed; see [LICENSE](LICENSE).

The downloads bundle ffmpeg as a separate program that VivaVox runs. The Windows and Linux downloads include an LGPL build of ffmpeg from [BtbN/FFmpeg-Builds](https://github.com/BtbN/FFmpeg-Builds), and its license text is included. The macOS downloads include a GPL build from [ffmpeg.martin-riedl.de](https://ffmpeg.martin-riedl.de/). ffmpeg's source is available from [ffmpeg.org](https://ffmpeg.org/download.html) and from those build projects.

The voice clean-up uses a trained noise model from [GregorR/rnnoise-models](https://github.com/GregorR/rnnoise-models), whose author states it is not subject to copyright.
