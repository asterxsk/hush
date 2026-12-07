<div align="center">
  <img src="assets/hush-256.png" width="96" height="96" alt="Hush app icon" />

  <h1>Hush</h1>

  <p><strong>Private, local speech-to-text dictation for Windows, macOS, and Linux.</strong></p>

  <p>
    <a href="https://github.com/asterxsk/hush/releases/latest">
      <img src="https://img.shields.io/github/v/tag/asterxsk/hush?sort=semver&style=flat-square&label=version&color=18181b" alt="Version" />
    </a>
    <a href="https://github.com/asterxsk/hush/actions/workflows/release.yml">
      <img src="https://img.shields.io/github/actions/workflow/status/asterxsk/hush/release.yml?style=flat-square&label=build" alt="Build Status" />
    </a>
    <a href="LICENSE">
      <img src="https://img.shields.io/github/license/asterxsk/hush?style=flat-square&color=2563eb" alt="MIT License" />
    </a>
    <img src="https://img.shields.io/badge/platform-Windows%20%7C%20macOS%20%7C%20Linux-52525b?style=flat-square" alt="Platforms: Windows, macOS, Linux" />
  </p>
</div>

Hush is a fast, native desktop dictation app built in Rust (`tao` + `wry`), React (Coss UI), and [`transcribe.cpp`](https://github.com/handy-computer/transcribe.cpp) (`ggml`). Every word is transcribed 100% locally on your machine with automatic GPU acceleration (**Vulkan** on Windows/Linux, **Metal** on Apple Silicon) and CPU fallback — no cloud accounts, no telemetry, and no Python runtime required.

---

## Highlights

- **100% Local & Private**: Runs GGUF and legacy GGML speech models directly via native `transcribe.cpp` (`v0.5.2`) and `ggml`.
- **Cross-Platform Native**: First-class support for **Windows**, **macOS** (Apple Silicon & Intel), and **Linux** (X11 & Wayland).
- **Hardware Acceleration**: Automatic GPU detection via **Vulkan** (Windows/Linux) and **Metal** (macOS Apple Silicon), with multi-ISA CPU fallback.
- **Global Dictation Shortcut**: `Alt+Space` (`Option+Space` on macOS) by default — supports **Toggle**, **Push to Talk**, and **Auto (Tap / Hold)** modes, plus `Escape` to cancel mid-dictation.
- **Floating Recording Pill**: Compact, non-activating, click-through overlay pill with live voice waveform bars (Windows & macOS) plus live system tray / menu bar status.
- **Smart Local Audio Pipeline**: Bundled **Silero VAD v6.2** filters silence locally, long-form chunking handles extended dictations, optional filler-word cleanup and custom vocabulary snapping (empty by default — add only the terms you want).
- **In-App Onboarding**: Guided first-run setup to download the recommended **Fluid Speech Pro (Q8_0)** model with SHA-256 verification, point to an existing models folder, or import from Handy.
- **Audio Feedback & History**: Bundled MIT/CC0 sound cues (`marimba`, `pop`, `soft`, `tick`), local dictation history with WAV playback and one-click re-transcription.

---

## Recommended Model Benchmarks — Fluid Speech Pro (`Q8_0`)

Hush recommends **Fluid Speech Pro (`Q8_0`, 705 MB)** — a 0.63B-parameter multilingual model fine-tuned from NVIDIA Parakeet TDT 0.6B v3 supporting **25 European languages** with automatic language detection (`CC BY 4.0`).

### Accuracy (Word Error Rate)

| Metric / Benchmark | Score | Notes |
| --- | --- | --- |
| **Open ASR Leaderboard Avg WER** | **6.06%** (~93.9% word accuracy) | #1 open ASR model under 1B parameters |
| **VoxPopuli** | **1.70% WER** | Clean parliamentary & formal speech |
| **SPGISpeech** | **2.31% WER** | Business & financial dictation |
| **Voice Arena Monsoon** | **3.71% WER** | General conversational speech |
| **Earnings-22** | **5.42% WER** | Technical / corporate audio |
| **Noisy Speech (URGENT 2024)** | **9.83% WER** | Background noise robustness |

### Speed Comparison (CPU Only vs. GPU Accelerated)

Typical reference estimates for transcribing a **10-second dictation clip** with `Fluid Speech Pro (Q8_0)` on `transcribe.cpp` (`ggml`):

| Platform | Reference Hardware | CPU Only | GPU Accelerated | Backend |
| --- | --- | --- | --- | --- |
| **Windows** | Average PC (6-core Core i5 / Ryzen 5 + RTX 3060 / RX 6600) | ~6–10× RT (~1.0–1.6 s) | **~25–45× RT (~0.22–0.40 s)** | Vulkan |
| **Linux** | Average PC (6-core Core i5 / Ryzen 5 + RTX 3060 / RX 6600) | ~6–10× RT (~1.0–1.6 s) | **~25–45× RT (~0.22–0.40 s)** | Vulkan |
| **macOS** | Apple Silicon M3 (Unified Memory) | ~8–12× RT (~0.8–1.2 s) | **~30–50× RT (~0.20–0.33 s)** | Metal |

> **Note:** `RT` = Real-Time factor (`audio duration ÷ processing time`; higher is faster). Actual speed varies with clip length, CPU ISA (AVX2/AVX-512/NEON), VRAM/unified memory bandwidth, and whether the model is already warm in memory.

---

## Installation

Download the latest release for your platform from **[GitHub Releases](https://github.com/asterxsk/hush/releases/latest)**:

### Windows (`x86_64`)
- **Installer (Recommended)**: Run `Hush-Setup-0.1.2.exe` (Inno Setup 6 per-user wizard — no admin rights required).
- **Portable**: Extract `Hush-Portable-0.1.2-windows-x86_64.zip` and run `hush.exe`.

### macOS (`arm64` Apple Silicon & `x86_64` Intel)
- **Guided Installer (Recommended)**: Open `Hush-Installer-0.1.2-macos-arm64.pkg` (or `x86_64.pkg`) — native Apple Installer wizard (`pkgbuild` + `productbuild`) that closes any running instance, installs `Hush.app` to `/Applications`, and launches first-run setup.
- **Disk Image**: Open `Hush-0.1.2-macos-arm64.dmg` (or `x86_64.dmg`) and drag **Hush** into **Applications**.
- **Uninstall**: Drag `Hush.app` to the Trash, or run `/Applications/Hush.app/Contents/Resources/uninstall.sh` to also clean up Login Items and optionally remove models/settings.

#### macOS Permissions
On first use, grant Hush:
1. **Microphone** (prompted automatically when you dictate).
2. **Accessibility** (*System Settings → Privacy & Security → Accessibility*) for automatic `⌘V` pasting into other apps.
3. **Input Monitoring** (if prompted) for the global `Option+Space` shortcut.

### Linux (`x86_64` / `aarch64`)
- **Debian / Ubuntu**:
  ```bash
  sudo apt install ./hush_0.1.2_amd64.deb
  ```
- **Portable Tarball**:
  ```bash
  tar -xzf hush-0.1.2-linux-x86_64.tar.gz
  cd hush-0.1.2-linux-x86_64
  ./install.sh
  ```
- **Auto-Paste Utility**: Install `xdotool` (X11) or `wtype` / `ydotool` (Wayland) so Hush can inject paste chords automatically (otherwise transcripts are still copied cleanly to your clipboard).

---

## Building from Source

### Prerequisites (All Platforms)
- [Rust](https://rustup.rs/) (stable toolchain, edition 2024)
- [Node.js](https://nodejs.org/) 20+ (for the React + Vite frontend)

### Windows
Requires MinGW-w64 UCRT (`gcc`, `g++`, `gendef`, `dlltool`, `windres`) and [Inno Setup 6](https://jrsoftware.org/isinfo.php) (`ISCC.exe`):
```powershell
powershell -ExecutionPolicy Bypass -File .\build.ps1
```
Outputs:
- `dist\Hush-Portable\hush.exe`
- `dist\Hush-Setup-0.1.2.exe`

### macOS
Requires Xcode Command Line Tools (`clang`, `pkgbuild`, `productbuild`, `sips`, `iconutil`), `cmake`, and optionally `create-dmg` (`brew install cmake create-dmg`):
```bash
./build-macos.sh                 # Defaults to host arch (arm64 with Metal, or x86_64)
./build-macos.sh --arch arm64    # Explicit Apple Silicon build
./build-macos.sh --arch x86_64   # Explicit Intel build
```
Outputs:
- `dist/Hush.app`
- `dist/Hush-Installer-0.1.2-macos-<arch>.pkg`
- `dist/Hush-0.1.2-macos-<arch>.dmg`

### Linux
Install system development libraries (Ubuntu/Debian):
```bash
sudo apt-get install -y build-essential pkg-config libgtk-3-dev libwebkit2gtk-4.1-dev \
    libayatana-appindicator3-dev libasound2-dev libx11-dev curl tar
./build-linux.sh
```
Outputs:
- `dist/hush-0.1.2-linux-<arch>.tar.gz`
- `dist/hush_0.1.2_<deb_arch>.deb` (when `dpkg-deb` is available)

---

## Data Locations

| Platform | Settings, Models & History | Logs |
| --- | --- | --- |
| **Windows** | `%APPDATA%\hush` | `%LOCALAPPDATA%\Hush\logs` |
| **macOS** | `~/Library/Application Support/hush` | `~/Library/Logs/Hush` |
| **Linux** | `~/.local/share/hush` | `~/.local/share/hush/logs` |

---

## Acknowledgments & Licenses

- **Hush** — MIT License ([LICENSE](LICENSE))
- **[transcribe.cpp](https://github.com/handy-computer/transcribe.cpp) & [ggml](https://github.com/ggml-org/ggml)** — MIT License
- **[Fluid Speech Pro](https://huggingface.co/Straylight-dev/fluid-speech-pro-gguf)** (Parakeet TDT 0.6B v3) — CC BY 4.0
- **[Silero VAD v6.2](https://huggingface.co/handy-computer/silero-vad-v6.2-gguf)** — MIT License
- **Sound Assets** — `marimba` & `pop` from Handy (MIT); `soft` & `tick` from Kenney Interface Sounds (CC0 1.0)
