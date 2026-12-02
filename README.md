<p align="center">
  <img src="src-tauri/icons/icon.png" alt="YT Downloader" width="128" height="128">
</p>

<h1 align="center">YT Downloader</h1>

<p align="center">
  <strong>Paste a link. Pick a quality. Hit download. It's yours.</strong>
</p>

<p align="center">
  <em>Any video. Any quality. Straight to your machine — no accounts, no cloud, no nonsense.</em>
</p>

<p align="center">
  <a href="https://github.com/Mrtracker-new/YT_Download">
    <img src="https://img.shields.io/badge/source-GitHub-181717?logo=github" alt="GitHub">
  </a>
  <img src="https://img.shields.io/badge/Tauri-2-24C8DB?logo=tauri&logoColor=white" alt="Tauri">
  <img src="https://img.shields.io/badge/Rust-stable-CE422B?logo=rust&logoColor=white" alt="Rust">
  <img src="https://img.shields.io/badge/React-18-61DAFB?logo=react&logoColor=black" alt="React">
  <img src="https://img.shields.io/badge/platform-Windows%20(macOS%2FLinux%20experimental)-444" alt="Platform">
  <img src="https://img.shields.io/badge/price-free%20forever-2ea44f" alt="Free">
</p>

---

## 🎬 Grab any video in three clicks

Found something on YouTube you want to keep? A playlist worth saving? A track you'd rather have as an MP3? **YT Downloader pulls it down for you** — full quality, on your hard drive, ready to watch or listen offline. Forever.

It speaks **YouTube, Vimeo, SoundCloud, and [1000+ other sites](https://github.com/yt-dlp/yt-dlp/blob/master/supportedsites.md)**. No sign-ups. No upload limits. No sketchy "DOWNLOAD NOW" buttons that install three toolbars. Just a clean little desktop app that does exactly what it says.

And it's a **real native app** — Rust + Tauri at the core, React on top. Not a browser tab wearing a costume. Fast to launch, light on memory, yours to keep.

## ✨ What it does

| | |
|---|---|
| 🎥 **Crisp video** | Up to **8K** — pick your codec too: **H.264, VP9, or AV1** |
| 🎵 **Audio, your way** | **MP3, Opus, M4A, FLAC, or WAV** at **128–320 kbps** — lossless for the music folk |
| 🖼️ **Cover art** | Embed the thumbnail right into your audio file — looks proper in every player |
| ⏭️ **SponsorBlock** | Auto-cut sponsors, intros, outros & more — community-sourced, off until you want it |
| 📃 **Whole playlists** | Fetch them all, cherry-pick the ones you want, queue and go |
| ⚡ **Live progress** | Real-time **speed + ETA bars** — 3 downloads running at once |
| ⏯️ **Real pause & resume** | Stops the actual process, not just the spinner — pick up right where you left off |
| 🕘 **History** | Every grab remembered, so you never download the same thing twice |
| 💬 **Subtitles** | Burn them into the MP4 or save them as a tidy `.srt` |

## 🎛️ Dial it in

Every download has its own knobs — set them per video, right before you hit go:

- **Quality + codec** — 8K down to 144p, paired with H.264 (max compatibility), VP9, or AV1 (smallest files). AV1/VP9 land as `.mkv`; H.264 stays `.mp4`.
- **Audio format + bitrate** — MP3/Opus/M4A for small, FLAC/WAV for lossless. Bitrate picker for the lossy ones.
- **Embed thumbnail** — tuck the cover art into the file so it shows up in your music player.
- **SponsorBlock** — flip it on, tick the segment types you want gone (sponsor, intro, outro, self-promo, and more). Off by default — nothing gets cut unless you say so.

## 🚀 Get going in a minute

**Platform policy:** Official releases and full testing target **Windows 10/11 (64-bit)**. macOS and Linux are **experimental** source-build targets (`ffmpeg` must be installed separately via Homebrew `brew install ffmpeg` on macOS).

**You'll need** — [Node 18+](https://nodejs.org) and [Rust](https://rustup.rs).
On Windows, also grab **Visual Studio Build Tools 2022** — just run `setup-prerequisites.bat` and it'll hold your hand through it (~20 min, once, ever).

```bash
git clone https://github.com/Mrtracker-new/YT_Download.git
cd YT_Download
npm install
npm run dev
```

A window pops up and you're in. `yt-dlp` and `ffmpeg` **download themselves** on first run — zero extra setup.

## 📦 Want a real installer?

```bash
npm run build
```

On Windows, your NSIS installer (`*-setup.exe`) lands in `src-tauri/target/release/bundle/nsis/` — double-click and share. Experimental macOS/Linux bundles can be built from source locally (not published in automated releases).

## 💡 Good to know

- **Instagram / Twitter / private Vimeo** — log into the site in Chrome first; the app borrows your cookies so the gated stuff just works.
- **Long video stuck on a purple bar?** That's not a freeze — it's ffmpeg stitching the final file together. Let it cook. ☕

## 🛠️ Built with

[Tauri 2](https://tauri.app) · [Rust](https://www.rust-lang.org) · [React](https://react.dev) · [Vite](https://vitejs.dev) · [yt-dlp](https://github.com/yt-dlp/yt-dlp) · [ffmpeg](https://ffmpeg.org)

---

<p align="center">
  <sub>Built with too much ☕ and a deep distrust of online video downloaders.</sub>
</p>
