# Decisions

## Android core retained in Rust (bumped to v0.2.6)
Blood v0.0.26 does not support Android targets (`not Android`), so Android keeps the existing Rust (`crates/hush-core` + `crates/hush-android`) + Kotlin wrapper stack with a clean minimal workspace `Cargo.toml` and version bump to `0.2.6`.

## macOS desktop targets Apple Silicon (arm64)
Blood v0.0.26 publishes native macOS compiler toolchains for Apple Silicon (`macos-arm64`, macOS 15+) only, so the Blood Edition macOS `.pkg` and `.dmg` installers target `arm64`.

## Transcribing HUD uses a dedicated waveform
While transcribing (`STATE_PROCESSING`), the Liquid Glass HUD switches from the active listening scope to a dedicated cool cyan-violet Prism Neural Cadence waveform so listening vs. transcribing is unmistakable at a glance.

## Installer & app icon packaging
Regenerated `assets/hush.ico` with standard 32-bit BGRA BMP/DIB entries (16–128px) plus 256px PNG, added Hush wizard artwork and explicit `IconFilename` entries in Inno Setup (`installer/hush.iss`), and set `WM_SETICON` on the Win32 main window so the icon appears consistently on the installer, wizard, shortcuts, and running app.
