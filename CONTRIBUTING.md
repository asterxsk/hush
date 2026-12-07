# Contributing to Hush

Thank you for your interest in contributing to **Hush**! Whether you're reporting a bug, improving platform support (Windows, macOS, Linux), or refining the UI, contributions are welcome.

## Code of Conduct

Please review and follow our [Code of Conduct](CODE_OF_CONDUCT.md) in all interactions.

## Ways to Contribute

- **Report bugs**: Open a [Bug Report](https://github.com/asterxsk/hush/issues/new?template=bug_report.yml) with your OS, architecture, GPU/CPU backend, model filename, and relevant log lines.
- **Suggest improvements**: Open a [Feature Request](https://github.com/asterxsk/hush/issues/new?template=feature_request.yml).
- **Submit pull requests**: Fix bugs, improve macOS/Linux/Windows integrations, or add tests and documentation.

## Development Setup

### Prerequisites
- **Rust** (stable toolchain, edition 2024)
- **Node.js** 20+ (for the React + Vite frontend in `frontend/`)

### Running Type Checks & Builds

1. **Frontend**:
   ```bash
   cd frontend
   npm install
   npm run build
   ```
2. **Platform builds**:
   - **Windows**: `powershell -ExecutionPolicy Bypass -File .\build.ps1 -Check` (or omit `-Check` for a full release + Inno Setup build)
   - **macOS**: `./build-macos.sh --check` (or `./build-macos.sh` to build `Hush.app`, `.pkg`, and `.dmg`)
   - **Linux**: `./build-linux.sh --check` (or `./build-linux.sh` to build `.tar.gz` and `.deb`)

## Pull Request Guidelines

1. Keep pull requests focused on a single bug fix or feature.
2. Preserve cross-platform compatibility (`#[cfg(target_os = "...")]` guards for OS-specific APIs).
3. Keep shell scripts (`*.sh`, `installer/macos/scripts/*`) using LF line endings.
4. Update `README.md` if your change affects user-facing behavior, build steps, or supported platforms.
5. Make sure the frontend builds cleanly (`npm run build`) and Rust compiles without new warnings.

## License

By contributing to Hush, you agree that your contributions will be licensed under the [MIT License](LICENSE).
