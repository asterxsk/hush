<div align="center">
  <img src="assets/hush-256.png" width="96" height="96" alt="Hush app icon" />

  <h1>Hush — Blood Edition</h1>

  <p><strong>Private, local speech-to-text dictation powered by Blood and transcribe.cpp.</strong></p>

  <p>
    <img src="https://img.shields.io/badge/version-0.2.6%20Blood-c1121f?style=flat-square" alt="Version 0.2.6 Blood" />
    <a href="LICENSE">
      <img src="https://img.shields.io/github/license/asterxsk/hush?style=flat-square&color=2563eb" alt="MIT License" />
    </a>
    <img src="https://img.shields.io/badge/platform-Windows%20%7C%20macOS%20%7C%20Linux%20%7C%20Android-52525b?style=flat-square" alt="Platforms" />
  </p>
</div>

Hush Desktop is rewritten from the ground up in **[Blood](https://github.com/anomalyco/blood)** (`v0.0.26`), replacing the previous Rust + React/WebView2 desktop stack (`68.86 MB`, 21 files, 14 DLLs, 2 EXEs) with a **single standalone native Windows executable (`54.26 MB`, 0 DLLs, 0 WebView2/Chromium)** powered by Direct3D 12 `pkg/ui`, static [`transcribe.cpp v0.6.0`](https://github.com/handy-computer/transcribe.cpp) (Vulkan GPU + CPU), and pure-Blood `bsqlite` SQLite.

---

## What's New in the Blood Rewrite

- **Single Native Binary, Zero WebView2, Zero External DLLs**:
  - **Blood Native (`dist/Hush-Blood`)**: `54.26 MB` single `hush.exe` (`55.99 MB` total with bundled Silero VAD & chimes), **0 DLLs**, **1 EXE**, Direct3D 12 GPU UI.
  - **Previous Rust Portable (`dist/Hush-Portable`)**: `68.86 MB` across **21 files**, **14 DLLs**, **2 EXEs** (`hush.exe` + `hush-cleanup.exe`), plus WebView2/Chromium runtime overhead.
- **Custom Living `Blood Pulse` Waveform (Default HUD)**:
  - A custom GPU-rendered crimson liquid Blood waveform where literal Blood surges, crests with wet specular highlights, and flings detached crimson droplets dynamically in response to spoken words.
  - Includes all 5 Blood Hex scopes as well: `Hex Pearl`, `Hex Ember`, `Ghost Matrix`, `Silk Braid`, and `Horizon Line` — switchable live in **Appearance**.
- **OS-Safe Global Hotkeys (`Win+Space` Without Windows Switching Languages)**:
  - Bind **`Win+Space`**, `Alt+Space`, `Right Alt`, `Ctrl+Shift+Space`, or custom chords with `WH_KEYBOARD_LL` + `VK 0xE8` Windows shell masking so `Win+Space` no longer pops up the Windows Input-Language Switcher or Start menu.
  - Prevents solo modifier triggers (`Left Alt`, `Right Alt`, `Left Win`) from firing accidentally during chords like `Alt+Tab` or `Win+E`, with explicit `Left` / `Either` / `Right` Alt filtering and `Hold / 2×`, `Hold`, `Tap`, and `2× tap` activation modes.
- **Full Blood Hex Feature Set + Quality-of-Life Upgrades**:
  - **Smart Autocorrect / Cleanup**: Removes fillers (`um`, `uh`, `you know,`), collapses stutters/repeats, executes spoken self-corrections (`"meet on Tuesday, scratch that, Thursday"` → `"Meet on Thursday"`), formats spoken lists (`number one... number two...`), pairs spoken quotes, strips stray asterisks, and auto-capitalizes sentences (while preserving filenames like `transcribe.cpp`). Includes an optional **Cloud AI Cleanup** tier (Groq / OpenAI / Anthropic via Windows WinHTTP + Credential Manager) with automatic local fallback and a live **Cleanup Sandbox**.
  - **Vocabulary (3 Tabs + Hex Importer)**: **Terms** (native `transcribe.cpp` biasing + fuzzy Levenshtein snapping), **Replacements** (`spoken => typed`, `~substring`), **Snippets** (`trigger => template`), and one-click **Import from Hex**.
  - **Per-App Modes & Output Pipeline**: Detects the active foreground `.exe` and applies per-app cleanup overrides, custom prompts, and auto-submit keys (`Enter`, `Ctrl+Enter`, `Shift+Enter`).
  - **Pure-Blood SQLite History (`bsqlite`)**: Stored at `%APPDATA%\hush\hush.db` with instant search, **Final / Raw / Diff** comparison view, retention presets (`Off`, `24h`, `7d`, `30d`, `Forever`), and **Transcribe File...** (WAV).
  - **Audio & Mic QoL**: `Other audio` control (`Off` | `Duck` | `Mute` | `Pause`), `Avoid Bluetooth mic` preference, bundled chimes (`Marimba`, `Pop`, `Soft`, `Tick`, `Off`), and `Paste Last` (`Ctrl+Alt+V`).

---

## Best Under-1 GB Local Speech Models

Hush curates four sub-1 GB pre-quantized GGUF models with one-click WinHTTP download and BCrypt SHA-256 verification:

| Model | Size | Accuracy | Languages | Highlights |
| --- | --- | --- | --- | --- |
| **Cohere Transcribe 2.0 Nano (`Q8_0`)** *(Default)* | **528 MB** | **1.59% WER** (LibriSpeech) | 14 + Auto | Fastest under-1 GB, 0% silence hallucinations, Apache 2.0, native Clean/Verbatim style |
| **Parakeet Unified EN 0.6B (`Q8_0`)** | **731 MB** | English SOTA | English | Ultra-crisp punctuation & technical English |
| **Nemotron Labs Unified ASR 0.6B (`Q8_0`)** | **740 MB** | High noise robustness | English | Strong accented & noisy-room speech |
| **Fluid Speech Pro (`Q8_0`)** | **705 MB** | 6.06% Open ASR Avg | 25 European | Broad European multilingual coverage (CC BY 4.0) |

---

## Building Desktop from Source (Windows · Blood)

### Prerequisites
- **[Blood](https://github.com/anomalyco/blood)** (`v0.0.26`+) with portable LLVM + Windows SDK toolchain (`%LOCALAPPDATA%\Programs\Blood`)
- Static `transcribe.cpp v0.6.0` libraries in `third_party/transcribe/transcribe/`

### Commands
```powershell
# Type-check & borrow-check
powershell -ExecutionPolicy Bypass -File .\build.ps1 -Check

# Run Blood unit tests (cleanup, vocabulary, diff, models, settings, bsqlite history)
powershell -ExecutionPolicy Bypass -File .\build.ps1 -Test

# Build release native binary + stage assets -> dist\Hush-Blood\hush.exe
powershell -ExecutionPolicy Bypass -File .\build.ps1
```

### CLI Flags
```powershell
.\dist\Hush-Blood\hush.exe                                         # Launch GUI + Tray + Blood Pulse HUD
.\dist\Hush-Blood\hush.exe --hidden                                # Start minimized to System Tray
.\dist\Hush-Blood\hush.exe --version                               # Print version & engine info
.\dist\Hush-Blood\hush.exe --check-cleanup "um, Tuesday scratch that Thursday"
.\dist\Hush-Blood\hush.exe --transcribe-wav <model.gguf> <clip.wav>
```

---

## Android (`arm64-v8a`)

The Android keyboard-aware floating pill app remains in `android/` and builds with JDK 21, Android SDK (API 35), NDK 27+, CMake/Ninja, and Rust (`aarch64-linux-android`):

```powershell
.\build-android.ps1
```

---

## Data Locations

| Platform | Settings, Models & History |
| --- | --- |
| **Windows (Blood)** | `%APPDATA%\hush\settings.json`, `%APPDATA%\hush\hush.db`, `%APPDATA%\hush\models` |
| **Android** | `/data/data/com.asterxsk.hush/files` |

---

## Acknowledgments & Licenses

- **Hush** — MIT License ([LICENSE](LICENSE))
- **[Blood](https://github.com/anomalyco/blood)** (`pkg/ui`, `pkg/bsqlite`)
- **[transcribe.cpp](https://github.com/handy-computer/transcribe.cpp) & [ggml](https://github.com/ggml-org/ggml)** — MIT License
- **[Cohere Transcribe 2.0 Nano](https://huggingface.co/CohereLabs)** — Apache 2.0
- **[Silero VAD v6.2](https://huggingface.co/handy-computer/silero-vad-v6.2-gguf)** — MIT License
- **Sound Assets** — `marimba` & `pop` from Handy (MIT); `soft` & `tick` from Kenney Interface Sounds (CC0 1.0)
