# Pora.UI

[Website & docs](https://porabuild.com/poraui) · [Blood showcase](https://porabuild.com/poraui/blood) · [Rune API](https://porabuild.com/poraui/rune) · [GPUI API](https://porabuild.com/poraui/gpui)

**Pora.UI** is an independent, open-source native UI component system built by Porabuild. Its canonical core lives in **Blood** (`bindings/blood`), with Rust compatibility bindings for **Rune** (`bindings/rune`) and **GPUI** (`bindings/gpui`) sharing one design grammar and token system:

| Binding | Path | Role / Runtime | Packages / Crates |
| --- | --- | --- | --- |
| **Blood** | [`bindings/blood`](bindings/blood) | Canonical core & live gallery · Blood 0.0.25 (`ui`, `ui.app`, `ui.web`) | `poraui.core`, `poraui.theme`, `poraui`, `poraui.scene`, `poraui.capture`, `poraui.terminal` |
| **Rune** | [`bindings/rune`](bindings/rune) | Rust compatibility binding · Rust 1.101 (`anomalyco/rune`) | `poraui-rune`, `poraui-rune-gallery` |
| **GPUI** | [`bindings/gpui`](bindings/gpui) | Rust compatibility binding · Rust 1.101 (`gpui = "=0.3.0"`) | `poraui-gpui-core`, `poraui-gpui-theme`, `poraui-gpui-components`, `poraui-gpui`, `poraui-gpui-web`, `poraui-gpui-gallery` |

## Default theme

Pora.UI defaults to **Gallery White with Pora Crimson** (matching the 8-pointed red star-flower brand), with a matching dark obsidian mode and **Poracode** indigo built in as a first-class preset:

- **Light (default):** `#f7f6f5` canvas, `#ffffff` surface, `#18181b` foreground, `#be1835` Pora Crimson accent (`#ffffff` on-accent).
- **Dark:** obsidian canvas & surface, `#fafafa` foreground, `#d91e3e` Pora Crimson accent (`#ffffff` on-accent).
- **Poracode preset:** `#5f6cd9` (light) / `#8892ef` (dark).

## Quick checks

For first-time Blood host prerequisites (Xcode Command Line Tools on macOS, Visual Studio Build Tools + LLVM on Windows, or distro packages + `wgpu-native 29.0.1.1` via `python3 bindings/blood/scripts/linux/setup.py` on Linux), see [`bindings/blood/docs/platforms.md`](bindings/blood/docs/platforms.md).

```sh
# Reference guard (blocks disallowed upstream brand references outside LICENSE/NOTICE)
python3 scripts/check_brand_guard.py

# Visual baseline check
python3 scripts/check_baselines.py

# Blood canonical core & gallery (Blood 0.0.25)
(cd bindings/blood && blood pkg fetch && blood load . && blood check && blood lint && blood test --guard)

# Rune binding (Rust 1.101)
(cd bindings/rune && cargo fmt --all -- --check && cargo clippy --all-targets --all-features -- -D warnings && cargo test --all-targets --all-features)

# GPUI binding (Rust 1.101)
(cd bindings/gpui && cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace)
```

## Screenshot baselines

Approved Pora.UI visual baselines for the Blood, Rune, and GPUI galleries live under [`baselines/`](baselines) and are verified by `scripts/check_baselines.py`.

## License

[Apache-2.0](LICENSE). See [NOTICE](NOTICE) for full third-party attribution and license notices.
