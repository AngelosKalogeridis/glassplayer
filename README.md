<div align="center">

<img src="src-tauri/icons/128x128@2x.png" alt="GlassPlayer Icon" width="112" height="112" />

# GlassPlayer

**A fast, frosted-glass desktop music player built with Tauri v2, Rust, and Svelte 5.**

[![Tauri v2](https://img.shields.io/badge/Tauri-v2.13-24C8DB?style=flat-square&logo=tauri&logoColor=white)](https://v2.tauri.app/)
[![Rust](https://img.shields.io/badge/Rust-2024_Edition-000000?style=flat-square&logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![Svelte 5](https://img.shields.io/badge/Svelte-5-FF3E00?style=flat-square&logo=svelte&logoColor=white)](https://svelte.dev/)
[![TypeScript](https://img.shields.io/badge/TypeScript-6-3178C6?style=flat-square&logo=typescript&logoColor=white)](https://www.typescriptlang.org/)
[![Platform](https://img.shields.io/badge/Platform-Windows_10%2F11-0078D6?style=flat-square&logo=windows&logoColor=white)](#download--install)
[![License: MIT](https://img.shields.io/badge/License-MIT-22C55E?style=flat-square)](#license)

<p>
  <a href="https://github.com/AngelosKalogeridis/glassplayer/releases/latest">
    <img src="https://img.shields.io/badge/Download_Latest_Release-Windows_x64-6366F1?style=for-the-badge&logo=github&logoColor=white" alt="Download Latest Release" />
  </a>
</p>

[Download](#download--install) · [Features](#features) · [Architecture](#architecture) · [Getting Started](#getting-started) · [Keyboard Shortcuts](#keyboard-shortcuts) · [Security](#security--reliability) · [License](#license)

</div>

<p align="center">
  <img src="docs/now-playing.png" alt="GlassPlayer Now Playing with Queue and Synced Lyrics" width="900" />
  <br />
  <sub><em>Now Playing — dynamic artwork ambient glass, drag-to-reorder Queue, and real-time Synced Lyrics</em></sub>
</p>

---

## Overview

**GlassPlayer** combines native Windows translucency with a low-overhead Rust audio engine and a responsive Svelte 5 interface. Designed for large local music collections, it pairs gapless playback and pure-Rust Opus decoding with synced lyrics, inline metadata & cover-art editing, playlists, watched folders, and direct Windows SMTC integration.

<p align="center">
  <img src="docs/preview.png" alt="GlassPlayer Library View" width="900" />
  <br />
  <sub><em>Library — frosted-glass track browser with Favorites, Albums, Artists, Playlists, CJK support, and custom GlassScrollbar</em></sub>
</p>

---

## Features

### Audio Engine & Playback
- **Broad Format Support** — Plays `MP3`, `MP2`, `FLAC` (including 24-bit & 5.1 surround), `M4A` / `MP4` / `M4B` (`AAC`, `ALAC`, `Opus`, `HE-AAC`), `AAC`, `WAV`, `AIFF`, `OGG`, `OPUS`, `WebM` / `MKA`, `CAF`, and `WMA` (via pure-Rust Symphonia + `opus1`, with native Windows Media Foundation fallback).
- **Pure-Rust Opus Decoding** — Uses [`opus1`](https://crates.io/crates/opus1) (port of libopus) alongside Symphonia and `rodio` with zero external C toolchain required.
- **Gapless Playback & Queue Controls** — Smooth track transitions, drag-and-drop queue reordering, shuffle, and repeat (`Off` / `All` / `One`).
- **Session Restore** — Automatically remembers your queue, current track, playback position, shuffle/repeat modes, and window geometry across launches.

### Frosted-Glass UI & Performance
- **Native Translucency** — Windows vibrancy glass aesthetics paired with a custom `GlassScrollbar` for effortless scrubbing through long lists.
- **Built for Large Libraries** — Parallel metadata scanning via `rayon`, virtualized track list rendering, and 320×320 JPEG disk-cached thumbnails.
- **Watched Folders** — Track local music folders and rescan on demand to pick up newly added files and updated tags.
- **International & CJK Ready** — Full IME composition handling, UTF-8 / UTF-16 BOM `.lrc` decoding, full-width bracket normalization, and safe UTF-8 boundary handling for Japanese/Korean/Chinese metadata.

### Library, Collections & Metadata
- **Multiple Views** — Browse by **All Songs**, **Favorites**, **Albums**, **Artists**, or custom **Playlists**.
- **Room-Scoped Actions** — Removing or clearing tracks inside **Favorites** or a **Playlist** only affects that collection (with instant Undo), leaving your Library intact.
- **Inline Metadata & Cover Editor** — Edit title, artist, album, year, genre, track number, and embedded artwork (single or batch) with immediate library, queue, and thumbnail refresh.

### Synced Lyrics
- **Metadata-First Matching** — Searches [LRCLIB](https://lrclib.net/) using embedded tag metadata (`title`, `artist`, `album`, duration) rather than raw filenames, plus local `.lrc` sidecar discovery.
- **Live Timing & Sync Shift** — Auto-scrolling timestamped lyrics with interactive delay adjustment saved directly back to embedded tags or `.lrc` files.
- **Copy & Extract** — One-click copy to clipboard or export lyrics anywhere as `.lrc` / `.txt` to share or back up.

### Native Desktop Integration
- **Direct Windows SMTC** — Native WinRT `SystemMediaTransportControls` integration for hardware media keys, track metadata, cover art, timeline position/seeking, and two-way Shuffle & Repeat sync.
- **System Tray & Single Instance** — Optional close-to-tray background playback and automatic focus handoff when launched a second time.
- **Optional Downloader (`yt-dlp`)** — Built-in download dialog supporting Opus or MP3 output with live progress updates and cancellation when `yt-dlp` and `ffmpeg` are available on `PATH`.

---

## Architecture

GlassPlayer splits UI rendering and system/audio work cleanly across a SvelteKit 3 frontend and a modular Rust/Tauri v2 backend:

```text
glassplayer/
├── src/                               # Svelte 5 + SvelteKit 3 + TypeScript frontend
│   ├── routes/
│   │   ├── +layout.ts                 # Static SPA configuration
│   │   └── +page.svelte               # App state, playback orchestration & shortcuts
│   └── lib/
│       ├── types.ts                   # Shared TypeScript models, LRC parser & shortcuts
│       ├── actions.ts                 # Svelte DOM actions (autofocus, click-outside)
│       ├── styles/app.css             # Frosted glass theme & layout styles
│       └── components/
│           ├── LibraryView.svelte     # Virtualized track list, Albums/Artists & tabs
│           ├── NowPlayingView.svelte  # Artwork stage, Queue, Info & Lyrics layout
│           ├── PlayerBar.svelte       # Transport, seek bar, volume & quick toggles
│           ├── LyricsPanel.svelte     # Synced lyrics view, timing shift, copy & export
│           ├── MetadataEditor.svelte  # Single/batch tag & cover art editor modal
│           ├── MetaPanel.svelte       # Audio properties & file metadata inspector
│           ├── ContextMenu.svelte     # Context-aware track & collection actions
│           ├── GlassScrollbar.svelte  # Custom draggable scrollbar overlay
│           └── ShortcutsModal.svelte  # Interactive keyboard shortcuts reference
└── src-tauri/                         # Rust + Tauri v2 backend
    ├── tauri.conf.json                # Window config, strict CSP & bundler settings
    └── src/
        ├── lib.rs                     # IPC commands, parallel scanner, lyrics & yt-dlp
        ├── engine.rs                  # Gapless audio engine (opus1 + Symphonia + rodio)
        ├── smtc.rs                    # Direct Windows SMTC (WinRT) media integration
        ├── thumbs.rs                  # Disk-cached 320x320 artwork thumbnails & validation
        ├── storage.rs                 # Atomic JSON persistence (library, playlists, session)
        └── main.rs                    # Desktop entry point
```

### Tech Stack

| Layer | Technologies |
| :--- | :--- |
| **Desktop Shell** | Tauri v2, `tauri-plugin-dialog`, `tauri-plugin-single-instance`, `tauri-plugin-window-state`, `window-vibrancy` |
| **Audio & Tags** | `rodio`, `symphonia`, `opus1`, `lofty`, `image`, `rayon` |
| **OS Integration** | `windows` (WinRT `SystemMediaTransportControls`), Tauri System Tray |
| **Frontend** | Svelte 5 (Runes), SvelteKit 3 (`adapter-static`), TypeScript, Vite |
| **Networking** | `reqwest` (HTTPS-only with system TLS & proxy support) |

---

## Getting Started

### Download & Install

Grab the prebuilt Windows 10/11 (64-bit) installer from the [**Latest Release**](https://github.com/AngelosKalogeridis/glassplayer/releases/latest):

- **`glassplayer_0.2.0_x64_en-US.msi`** — Windows MSI installer (**recommended**)
- **`glassplayer_0.2.0_x64-setup.exe`** — NSIS setup installer

> **SmartScreen note:** Because releases are currently unsigned, Windows SmartScreen may show a prompt on first launch — click **More info → Run anyway** to install.

### Build from Source — Prerequisites

- **OS:** Windows 10 / 11 (recommended for Acrylic/Mica vibrancy and native SMTC)
- **Node.js:** v20 or newer (`npm`)
- **Rust:** Stable toolchain via [rustup](https://rustup.rs/) + MSVC Build Tools (Visual Studio Build Tools with C++ workload)
- **WebView2:** Pre-installed on Windows 11 (and available via Microsoft Edge WebView2 Runtime on Windows 10)
- **Optional (for built-in downloads):** [`yt-dlp`](https://github.com/yt-dlp/yt-dlp) and [`ffmpeg`](https://ffmpeg.org/) installed on your system `PATH`

### Development

```bash
# 1. Clone the repository
git clone https://github.com/AngelosKalogeridis/glassplayer.git
cd glassplayer

# 2. Install frontend dependencies
npm install

# 3. Run the desktop app in development mode
npm run tauri dev
```

> **Windows PowerShell note:** If your PowerShell execution policy blocks `npm.ps1`, run `npm.cmd install` and `npm.cmd run tauri dev` instead.

### Production Build

Release builds enable LTO, single codegen unit, `opt-level = 3`, and binary stripping:

```bash
npm run tauri build
```

Installers and executables are generated under `src-tauri/target/release/bundle/`.

### Verification & Tests

```bash
# Frontend typecheck & production bundle
npm run check
npm run build

# Rust lints & unit tests
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml --lib
```

---

## Keyboard Shortcuts

Press `?` or `F1` anywhere inside GlassPlayer to open the interactive shortcuts overlay.

<details>
<summary><strong>View full shortcut reference</strong></summary>

### Playback & Media Keys
| Shortcut | Action |
| :--- | :--- |
| `Space` / `Media Play` | Play / Pause |
| `Shift+Space` / `Media Stop` | Stop |
| `Ctrl+←` / `Media Prev` | Previous song |
| `Ctrl+→` / `Media Next` | Next song |
| `←` / `→` | Seek 5 seconds back / forward |
| `S` | Toggle Shuffle |
| `R` | Cycle Repeat (`Off` → `All` → `One`) |
| `M` | Mute / Unmute |
| `T` | Toggle remaining time / total duration |

### Navigation & Panels
| Shortcut | Action |
| :--- | :--- |
| `Click cover` | Open Now Playing |
| `Esc` | Back to Library / Close modal / Clear selection |
| `Ctrl+B` | Toggle Queue panel |
| `Ctrl+I` | Toggle Song Info panel |
| `Ctrl+L` | Toggle Lyrics panel |
| `Ctrl+F` / `/` | Focus search filter |
| `?` / `F1` | Show / hide shortcuts |

### Library & Queue Management
| Shortcut | Action |
| :--- | :--- |
| `↑` / `↓` | Move highlight (`Shift+↑/↓` extends selection) |
| `Enter` / `Double-click` | Play selected song |
| `F2` | Edit song metadata & cover art |
| `Alt+↑` / `Alt+↓` | Reorder queue (Now Playing) |
| `Delete` | Remove from current section (Library, Favorites, Playlist, or Queue) |
| `Ctrl+A` | Select all |
| `Ctrl+Z` | Undo last removal |

</details>

---

## Security & Reliability

GlassPlayer is hardened for safe everyday use on untrusted local media and URLs:

- **Strict Content Security Policy** — Disallows remote script/object/frame loading (`default-src 'self'; object-src 'none'; frame-ancestors 'none'`).
- **Validated Media & Artwork** — All IPC audio commands validate file paths and extensions; cover art enforces a strict image MIME whitelist (blocking SVG/script Data-URI injection) and size limits.
- **Hardened `yt-dlp` Execution** — Resolves binaries strictly from system `PATH`, blocks non-HTTP(S) schemes and private/loopback/link-local SSRF hosts, and passes `--ignore-config --no-exec --`.
- **HTTPS-Only Network Requests** — Lyrics lookups use `reqwest` over TLS with response size caps (no shell `curl` calls).
- **Atomic Persistence** — Library state, collections, sessions, and exported lyrics are written atomically to prevent corruption on unexpected exits.

---

## Local Data Storage

GlassPlayer keeps all user data out of the project directory in your OS standard application folders:

- **App Data** (`%APPDATA%\com.angel.glassplayer\` on Windows): `library.json`, `folders.json`, `collections.json`, `session.json`
- **Cache** (`%LOCALAPPDATA%\com.angel.glassplayer\thumbs\` on Windows): resized 320×320 JPEG artwork thumbnails

---

## License

Distributed under the **MIT License**. See [LICENSE](LICENSE) for full details.
