# clipforge

**Drop a video, pick a destination, shrink it locally — a simple HandBrake alternative written in Rust.**

HandBrake is excellent, but most of the time you don't need codec knobs.
You need *"make this small enough to send"*, *"give me the audio"*,
*"make it vertical for Reels"*. clipforge asks where the video is going,
not how H.264 rate control works. Everything runs on your own computer:
no accounts, no uploads, no cloud.

![clipforge GUI with a batch queue](docs/screenshot.png)

## Features

- **Drag & drop batch queue** — add many files, convert them in order,
  watch per-file progress, cancel any time. One bad file never stops
  the rest of the queue.
- **Destination presets**, not codec settings (table below).
- **Honest size estimates** — a range, not a fake-exact number.
- **Never overwrites** — if `clip-small-for-sharing.mp4` exists, the next
  one is `clip-small-for-sharing-1.mp4`.
- **CLI included** — the same presets for scripts and automation.
- **Local only** — conversion happens on your machine via your own
  FFmpeg install (see [FFmpeg requirement](#ffmpeg-requirement-and-licence)).

## Presets

| Preset id | What it does |
|---|---|
| `small-for-sharing` | Shrink to at most ~25 MB (bitrate calculated from duration) for chat apps and email. Max 1280px wide, H.264 + AAC. |
| `high-quality` | Full resolution, near-lossless H.264 (CRF 18, slow preset) + 192 kbps AAC. For archiving. |
| `audio-only-mp3` | Extract the soundtrack as a 192 kbps MP3. |
| `short-gif` | First 10 seconds as a 480px-wide, 12 fps GIF with a generated palette. |
| `vertical-9-16` | Centre-crop to 9:16 (720×1280, or 1080×1920 from large sources) for Reels / Shorts / TikTok. |
| `burn-subtitles` | Render the file's embedded subtitle track into the picture. If the file has no subtitle track, clipforge says so instead of guessing. |

## Install

### Release binaries

Download the archive for your platform from the
[Releases page](https://github.com/mvonline/clipforge/releases)
(`clipforge-x86_64-unknown-linux-gnu.tar.gz`,
`clipforge-aarch64-apple-darwin.tar.gz`,
`clipforge-x86_64-apple-darwin.tar.gz`,
`clipforge-x86_64-pc-windows-msvc.zip`), verify it against
`SHA256SUMS.txt`, unpack, and run `clipforge`. Release builds carry
GitHub build-provenance attestations.

### From source (Cargo)

```sh
git clone https://github.com/mvonline/clipforge
cd clipforge
cargo install --path .
clipforge
```

For a CLI-only build without the GUI: `cargo install --path . --no-default-features`.

On Linux, building the GUI needs the usual X11/Wayland development
libraries, e.g. on Debian/Ubuntu:
`sudo apt install libxkbcommon-dev libwayland-dev libx11-dev`.

## FFmpeg requirement and licence

clipforge does **not bundle FFmpeg** and never downloads it silently.
It runs the `ffmpeg`/`ffprobe` already installed on your system as
separate processes. If they are missing, clipforge tells you how to
install them:

```sh
# Windows
winget install Gyan.FFmpeg
# macOS
brew install ffmpeg
# Debian/Ubuntu
sudo apt install ffmpeg
# Fedora / Arch
sudo dnf install ffmpeg   # or: sudo pacman -S ffmpeg
```

If your binaries live somewhere unusual, point `CLIPFORGE_FFMPEG` and
`CLIPFORGE_FFPROBE` at them.

Why this design: FFmpeg is primarily LGPL v2.1+, and common builds enable
GPL components (e.g. libx264, which clipforge's presets use). Shipping an
FFmpeg binary would make clipforge responsible for that build's licence
obligations and corresponding source. Running your system's FFmpeg as a
separate process keeps clipforge itself cleanly MIT-licensed and lets you
use whichever FFmpeg build your platform provides. Note that codec
availability therefore depends on your FFmpeg build: presets need
`libx264`, `aac` and `libmp3lame`, and subtitle burn-in needs libass —
all present in mainstream builds. See <https://ffmpeg.org/legal.html>.

## Usage

### GUI

```sh
clipforge                                  # open the GUI
clipforge gui holiday.mp4 lecture.mkv      # open with files queued
clipforge gui --preset vertical-9-16 clip.mp4
```

Drag files onto the window (or use **Add files…**), pick a destination
on the left, choose an output folder, and press **Convert queue**.

### CLI

```sh
clipforge presets
clipforge probe holiday.mp4
clipforge convert --preset small-for-sharing holiday.mp4
clipforge convert --preset audio-only-mp3 --out-dir ~/Music *.mkv
```

`convert` accepts many files and processes them as a batch queue: a
failure on one file is reported and the rest still convert. Exit code is
non-zero if any file failed.

## Honest limits

- This is deliberately **not** a timeline editor: no trimming UI, no
  multi-segment cuts, no filters beyond the presets, no DVD/Blu-ray
  ripping, no downloading from websites.
- `small-for-sharing` targets ~25 MB via average bitrate. Very long or
  very complex clips will look soft — that's physics, not a bug. The
  estimate range shown before converting is approximate.
- `burn-subtitles` only works when the file already contains a subtitle
  track; clipforge does not generate or fetch subtitles.
- `short-gif` always takes the first 10 seconds.
- Output formats are fixed per preset (MP4/MP3/GIF). If you need MKV,
  AV1, 10-bit, or precise rate control, HandBrake and raw ffmpeg remain
  the right tools — clipforge is the simple front door, not a replacement
  for everything they do.

## Development

```sh
cargo test        # unit tests + integration tests (generate tiny clips via lavfi)
cargo clippy --all-targets
cargo fmt
```

Integration tests skip gracefully when ffmpeg/ffprobe are absent.

## Licence

MIT — see [LICENSE](LICENSE). FFmpeg is a separate program under its own
licence; clipforge neither bundles nor links it.
