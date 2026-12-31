<div align="center">
  <img src="assets/hush-256.png" width="96" height="96" alt="Hush app icon" />

  <h1>Hush</h1>

  <p><strong>Private, local speech-to-text dictation for Windows, macOS, Linux, and Android.</strong></p>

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
    <img src="https://img.shields.io/badge/platform-Windows%20%7C%20macOS%20%7C%20Linux%20%7C%20Android-52525b?style=flat-square" alt="Platforms: Windows, macOS, Linux, Android" />
  </p>
</div>

Hush is a fast, native dictation app for desktop and Android powered by [`transcribe.cpp`](https://github.com/handy-computer/transcribe.cpp) (`ggml`). Every word is transcribed 100% locally on your device with automatic GPU acceleration (**Vulkan** on Windows/Linux, **Metal** on Apple Silicon) and CPU fallback, plus **ARM64 NEON** on Android — no cloud accounts, no telemetry, and no Python runtime required.

---

## Highlights

- **100% Local & Private**: Runs pre-quantized GGUF speech models directly via native `transcribe.cpp` and `ggml` with bundled **Silero VAD v6.2** silence filtering.
- **Cross-Platform Native**: First-class apps for **Windows** (`x86_64`), **macOS** (`arm64` Apple Silicon), **Linux** (`x86_64`), and **Android** (`arm64-v8a`).
- **GPU-Rendered Floating HUD**: Compact, non-activating recording pill with 6 live voice waveform styles (`Blood Pulse`, `Pearl Wave`, `Ember Glow`, `Ghost Matrix`, `Silk Braid`, `Horizon Line`) plus a dedicated **Prism Neural Cadence** transcribing waveform.
- **Flexible Global Hotkeys**: Bind `Win+Space`, `Alt+Space`, `Option+Space`, `Right Alt`, or custom chords with **Hold / 2×**, **Hold**, **Tap**, and **2× tap** activation modes, `Escape` to cancel mid-dictation, and `Ctrl+Alt+V` to paste the last transcript.
- **Smart Cleanup & Vocabulary**: Removes fillers and stutters, handles spoken self-corrections (*"meet on Tuesday, scratch that, Thursday"*), formats spoken lists and quotes, and supports custom **Terms**, **Replacements**, **Snippets**, and per-app modes with optional cloud AI cleanup fallback.
- **Noise Suppression & Universal Mute**: Built-in local [DPDFNet](https://github.com/Mindal1ka/dpdfnet-denoiser) neural noise suppression (**Light** and **Quality** models, per-microphone toggles, strength sliders, and before/after meters) across **Windows** (system-wide audio effect), **macOS**, and **Linux** (real-time dictation capture), plus **Universal Mute** with an optional global shortcut and distinct mute/unmute audio cues.
- **Local History & File Transcription**: Searchable SQLite history with **Final / Raw / Diff** comparison, configurable retention, tactile control click sounds, audio feedback chimes (`Marimba`, `Pop`, `Soft`, `Tick`), and one-click WAV file transcription.
- **Android Keyboard-Aware Floating Pill**: Android `AccessibilityService` overlay floats directly above your existing keyboard (Gboard, Samsung Keyboard, SwiftKey, etc.) without replacing it.

---

## Local Speech Models

Hush includes built-in one-click downloads with SHA-256 verification for sub-1 GB GGUF models, or you can import any local `.gguf` model:

| Model | Size | Accuracy | Languages | Highlights |
| --- | --- | --- | --- | --- |
| **Cohere Transcribe 2.0 Nano (`Q8_0`)** *(Default)* | **528 MB** | **1.59% WER** (LibriSpeech) | 14 + Auto | Fast under-1 GB, zero silence hallucinations, Apache 2.0 |
| **Fluid Speech Pro (`Q8_0`)** | **705 MB** | **6.06%** Open ASR Avg | 25 European | Multilingual European speech, automatic language detection (CC BY 4.0) |
| **Parakeet Unified EN 0.6B (`Q8_0`)** | **731 MB** | English SOTA | English | Crisp punctuation and technical English |
| **Nemotron Labs Unified ASR 0.6B (`Q8_0`)** | **740 MB** | High noise robustness | English | Strong accented and noisy-room recognition |

---

## Installation

Download the latest release for your platform from **[GitHub Releases](https://github.com/asterxsk/hush/releases/latest)**:

### Windows (`x86_64`)
- **Installer (Recommended)**: Run `Hush-Setup-<version>.exe` (per-user installer, no admin rights required).
- **Portable**: Extract `Hush-Portable-<version>-windows-x86_64.zip` and run `hush.exe`.

Hush includes [DPDFNet Denoiser](https://github.com/Mindal1ka/dpdfnet-denoiser) on Windows. Open **Noise Suppression**, check the microphones you want to clean and select **Apply**. The Windows default input is preselected. Windows asks for administrator access and briefly restarts audio. The effect works across applications while Hush runs. Uncheck a device and apply to restore its previous effects. For a portable copy, do this before deleting Hush.

Light and Quality run locally. Each microphone has a separate switch, strength slider and before/after meters. **Universal Mute** controls all active Windows microphone inputs, including unchecked devices, and plays distinct audio cues when muting and unmuting. Its shortcut starts unassigned. Choose **Assign** to record a shortcut or **Clear** to remove it.

### macOS (`arm64` Apple Silicon · macOS 15+)
- **Guided Installer (Recommended)**: Open `Hush-Installer-<version>-macos-arm64.pkg` to install `Hush.app` into `/Applications`.
- **Disk Image**: Open `Hush-<version>-macos-arm64.dmg` and drag **Hush** into **Applications**.
- **Uninstall**: Drag `Hush.app` to the Trash, or run `/Applications/Hush.app/Contents/Resources/uninstall.sh`.
- **Noise Suppression & Universal Mute**: Bundled local DPDFNet (**Light** and **Quality**) cleans selected microphones during Hush dictation, and **Universal Mute** controls CoreAudio microphone inputs with an optional global shortcut and mute/unmute audio cues.

#### macOS Permissions
On first use, grant Hush:
1. **Microphone** (prompted automatically when you dictate).
2. **Accessibility** (*System Settings → Privacy & Security → Accessibility*) for automatic `⌘V` pasting.
3. **Input Monitoring** (if prompted) for global dictation shortcuts.

### Linux (`x86_64`)
- **Debian / Ubuntu**:
  ```bash
  sudo apt install ./hush_<version>_amd64.deb
  ```
- **Portable Tarball**:
  ```bash
  tar -xzf hush-<version>-linux-x86_64.tar.gz
  ./hush-<version>-linux-x86_64/hush
  ```
- **Auto-Paste Utility**: Install `xdotool` (X11) or `wl-clipboard` / `wtype` (Wayland) for automatic pasting; transcripts are always copied to your clipboard as well.
- **Noise Suppression & Universal Mute**: Bundled local DPDFNet (**Light** and **Quality**) cleans selected microphones during Hush dictation, and **Universal Mute** controls PipeWire/PulseAudio (`pactl`) or ALSA microphone inputs with an optional global shortcut and mute/unmute audio cues.

### Android (Android 8.0+, 64-bit ARM)
Download `Hush-<version>-android.apk` from **[GitHub Releases](https://github.com/asterxsk/hush/releases/latest)** and install it.

#### Android Setup
1. Grant **Microphone** (and **Notifications** on Android 13+) inside Hush.
2. Enable **Hush keyboard floating pill** under *Settings → Accessibility → Installed apps*.
3. **Android 13+ sideloading tip**: If Android blocks the Accessibility toggle, open *App Info → ⋮ (top-right) → Allow restricted settings*, then return to Accessibility and enable Hush.

---

## Building from Source

### Desktop (Windows, macOS, Linux)
Desktop is built with **[Blood](https://github.com/anomalyco/blood)** (`v0.0.26`) and `transcribe.cpp` (`v0.6.0`).

- **Windows** requires stable Rust (MSVC x64) and Visual Studio C++ build tools for the bundled noise engine. The first build downloads and verifies both Ceva models and ONNX Runtime.
  ```powershell
  powershell -ExecutionPolicy Bypass -File .\build.ps1 -Test
  powershell -ExecutionPolicy Bypass -File .\build.ps1
  ```
- **macOS (arm64)** (requires stable Rust + Blood):
  ```bash
  ./build-macos.sh --arch arm64
  ```
- **Linux (x86_64)** (requires stable Rust + Blood):
  ```bash
  ./build-linux.sh
  ```

### Android (`arm64-v8a`)
Android uses Kotlin + Jetpack Compose with a Rust/JNI core (`crates/hush-core`, `crates/hush-android`). Requires JDK 21, Android SDK (API 35), NDK 27+, CMake/Ninja, and Rust (`aarch64-linux-android`):

```bash
./build-android.sh --assemble-release
```

---

## Data Locations

| Platform | Settings, Models & History |
| --- | --- |
| **Windows** | `%APPDATA%\hush\` |
| **macOS** | `~/Library/Application Support/hush/` |
| **Linux** | `~/.local/share/hush/` |
| **Android** | `/data/data/com.asterxsk.hush/files/` |

---

## Acknowledgments & Licenses

- **Hush** — MIT License ([LICENSE](LICENSE))
- **[Blood](https://github.com/anomalyco/blood)** (`pkg/ui`, `pkg/bsqlite`)
- **[transcribe.cpp](https://github.com/handy-computer/transcribe.cpp) & [ggml](https://github.com/ggml-org/ggml)** — MIT License
- **[Cohere Transcribe 2.0 Nano](https://huggingface.co/CohereLabs)** — Apache 2.0
- **[Fluid Speech Pro](https://huggingface.co/Straylight-dev/fluid-speech-pro-gguf)** — CC BY 4.0
- **[Silero VAD v6.2](https://huggingface.co/handy-computer/silero-vad-v6.2-gguf)** — MIT License
- **Sound Assets** — `marimba` & `pop` from Handy (MIT); `soft` & `tick` from Kenney Interface Sounds (CC0 1.0)
