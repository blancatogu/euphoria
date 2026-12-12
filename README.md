# euphoria

<img src="assets/icon.png" width="96" align="right" alt="euphoria icon">

A native desktop music player written in Rust: no Electron, no web view, one ~14 MB executable.
It started as a remake of [rootscripts/riff](https://github.com/rootscripts/riff) and keeps that app's audio presets.

- **Streaming**: search YouTube Music (its own API: artist, album and duration included), YouTube and SoundCloud, or paste any link
- **Local library**: MP3, FLAC, WAV, OGG, M4A/AAC/ALAC natively, plus Opus/WebM and anything else through ffmpeg
- **Audio editor**: the original's six presets with identical values, plus your own saved presets
- **Downloads**: a rewritten download manager (see below)
- **Spotify import**: playlists, albums and tracks, matched to playable YouTube Music audio; no Spotify login
- **Discord Rich Presence**: "Listening to euphoria" with cover, artist and a live progress bar
- **Massive bass boost** (up to +24 dB with a sub-octave generator) and **volume up to 400%** with a safety limiter
- **Synced lyrics**: a local `.lrc` file, then the cache, then LRCLIB; click a line to seek
- Favorites, playlists (importable and re-syncable from a URL), queue, history, shuffle and repeat,
  a spectrum visualizer, and resume-where-you-left-off

## Audio effects

The signal path copies the original Web Audio graph, so the presets sound the same:

```
source → resampler (vinyl rate × pitch) → WSOLA time-stretch (tempo)
       → 3-band EQ (200 Hz shelf / 1 kHz / 4 kHz shelf) → 10-band EQ (32 Hz … 16 kHz)
       → dry + waveshaper distortion + 300 ms echo (fb 0.35) + convolution reverb
       → preset gain → limiter (-2 dB, 20:1)
```

| Preset | Rate | Speed | Reverb | Echo | Distortion | Gain |
|---|---|---|---|---|---|---|
| Default | 1.00 | 1.00 | – | – | – | 1.00 |
| Speed up (orig pitch) | 1.00 | 1.35 | – | – | – | 1.00 |
| Speed up | 1.30 | 1.00 | – | – | – | 1.00 |
| Slowed + reverb | 0.82 | 1.00 | 65 | 15 | – | 1.00 |
| Nightcore | 1.25 | 1.00 | 20 | – | – | 1.00 |
| Distortion | 1.00 | 1.00 | – | – | 75 | 1.25 |

Pitch (±12 semitones) is independent of tempo. Presets exported from the original Riff
(`speedPitch`, `eqBands`, …) can be imported from Settings.

Render any file with a preset from the command line:

```
euphoria render song.flac "Slowed + reverb" out.wav
```

## Downloads: what changed

| Original | Remake |
|---|---|
| one background job at a time | queue with 1–8 parallel jobs (default 3) |
| no progress shown | percent, size, speed, ETA, playlist item *i of n*, and phase |
| killed after 10 minutes, failure ignored | resumable `.part` files and automatic retries with exponential backoff; permanent errors (private or removed videos) are not retried |
| single tracks only | whole playlists, albums and SoundCloud sets, each in its own folder |
| `--audio-format best` | MP3 (best VBR), M4A, Opus, FLAC or the original stream |
| no tags | embedded metadata and a square-cropped cover |
| fetches duplicates again | a download archive skips tracks you already have |
| silent failures | yt-dlp's actual error message, plus Cancel, Retry, Play and Open folder |
| — | finished files join the library and play offline from then on |

## Requirements

- **yt-dlp** (search, streaming and downloads). Use *Downloads → Options & tools → Install / repair yt-dlp*,
  or put it on your `PATH`.
- **ffmpeg** (strongly recommended: streaming, conversion and cover art), e.g. `winget install Gyan.FFmpeg`.
  Without it, the app falls back to caching AAC streams before playing them.

The app looks for tools in: `EUPHORIA_YTDLP` / `EUPHORIA_FFMPEG`, its data folder's `bin/`, next to the exe,
WinGet's links and package folders, `PATH`, and the registry PATH (so a fresh `winget install` works without a restart).

Check everything end to end (search on all three services, streaming, lyrics, and optionally real downloads):

```
euphoria doctor
euphoria doctor --download C:\temp\test --playlist "https://www.youtube.com/playlist?list=…"
euphoria doctor --spotify "https://open.spotify.com/playlist/…"
```

## Build

```
cargo build --release --target-dir build   # build/release/euphoria.exe
cargo test --target-dir build              # DSP, presets, lyrics, downloader, Spotify, Discord, migration
```

Data (settings, library, lyrics, covers) lives in `%APPDATA%\Euphoria`; set `EUPHORIA_DATA_DIR` to change it.
A pre-rebrand `%APPDATA%\Riff-rs` folder is moved there automatically on first launch.
It never touches the original Riff app's `%APPDATA%\Riff`.

## Layout

| File | Purpose |
|---|---|
| `src/dsp.rs` | biquads, FFT convolution reverb, echo, waveshaper, limiter, resampler, WSOLA |
| `src/presets.rs` | settings model and the built-in presets |
| `src/player.rs` | cpal output, producer thread and ring buffer |
| `src/source.rs` | symphonia decoder and ffmpeg pipe decoder |
| `src/downloader.rs` | download queue and workers |
| `src/tools.rs` | yt-dlp / ffmpeg discovery, search, stream resolving |
| `src/library.rs`, `src/lyrics.rs` | library, tags, playlists, LRC parsing and LRCLIB |
| `src/app.rs`, `src/visualizer.rs` | egui interface |
| `src/render.rs`, `src/doctor.rs` | `render` and `doctor` commands |

## Branding

`python scripts/make_icon.py` regenerates `assets/icon.png`, `assets/icon.ico` (embedded in the .exe
by `build.rs`) and `assets/discord-logo.png`. For Discord, upload `discord-logo.png` to your Discord
application under **Rich Presence → Art Assets** with the key `logo`; it's shown next to the cover
(or instead of it for local files).
