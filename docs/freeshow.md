# Starting and stopping VivaVox from FreeShow

[FreeShow](https://freeshow.app) can run an action when a slide is shown. Its **Send REST command** action (`send_rest_command`) sends a web request to any address, so a slide can start or stop a VivaVox recording. No bridge program is needed, because VivaVox listens for plain HTTP requests.

## Setup

1. Install and start VivaVox on the computer that records (see the [README](../README.md)). If FreeShow runs on the same computer, the default address `127.0.0.1:5111` is right.
2. Check the input in the VivaVox page, `http://127.0.0.1:5111/`: the level meter moves when someone speaks into the microphone, before any recording is started.

If FreeShow runs on a different computer, set `bind` to `0.0.0.0:5111`, set a `token`, restart VivaVox, and use the recording computer's network address in the URLs below, adding `?token=<token>`.

## Slide actions

**On the first slide of the sermon**, add an action:

- Action: **Send REST command**
- URL: `http://127.0.0.1:5111/start`
- Method: `GET` (or `POST`)

**On the first slide after the sermon** (the next song, announcements or closing), add:

- Action: **Send REST command**
- URL: `http://127.0.0.1:5111/stop`
- Method: `GET` (or `POST`)

No headers or payload are needed.

To give the recording a name of your own, add it to the start URL: `http://127.0.0.1:5111/start?name=sermon-{date}` saves `sermon-2026-12-20.wav`.

Start and stop are safe to repeat: a second start while recording does nothing and keeps the same file, and a stop while nothing is recording does nothing. So going back to the sermon's first slide does not start a second file.

## Checking

- `http://127.0.0.1:5111/status` shows whether VivaVox is recording.
- The recordings are listed in the VivaVox page and at `http://127.0.0.1:5111/recordings`.
- To try the calls without FreeShow, open the start and stop URLs in a browser.

If the recording should stop even if nobody moves to the next slide, set `max_minutes` to a length a little longer than the longest service.
