# Pora.UI (Blood Canonical Core)

Canonical Blood (`0.0.25`) UI component library, headless surface FFI exporter (`poraui.surface_ffi`), native gallery, and WebAssembly/WebGPU showcase for **Pora.UI**.

See the [repository README](../../README.md) for the full monorepo overview (Blood, Rune, and GPUI) and [`docs/platforms.md`](docs/platforms.md) for host prerequisites.

## Quick Start

Create a Blood project outside this workspace with `package.blood` and `main.blood`:

```blood
Package {
    name: "sample_button"
    entry: "sample_button.main"
    deps: [
        Dep { name: "ui", source: .Blood, allow_ffi: true, allow_callbacks: ["blood_ui_live_relayout_cb"] }
        Dep { name: "ui.app", source: .Blood, allow_ffi: true }
        Dep { name: "poraui.core", source: .Git { url: "https://github.com/Porabuild/PoraUI.git", tag: "v0.2.0", path: "bindings/blood/packages/core" } }
        Dep { name: "poraui.theme", source: .Git { url: "https://github.com/Porabuild/PoraUI.git", tag: "v0.2.0", path: "bindings/blood/packages/theme" } }
        Dep { name: "poraui", source: .Git { url: "https://github.com/Porabuild/PoraUI.git", tag: "v0.2.0", path: "bindings/blood/packages/components" } }
    ]
}
```

```blood
namespace sample_button

@derive(Copy)
priv enum Msg { Act }
priv struct Model {
    theme: poraui.theme.Theme
    on: bool = false
}

priv fn draw(s: Model, mut v: ui.View<Msg>) {
    let t = s.theme
    poraui.page(mut v, "page", t) { mut v =>
        v.col("sample", ui.Box { w: .Fixed(360.0), gap: 12.0, align: .Center }) { mut v =>
            poraui.button(mut v, "save", if s.on { "Saved" } else { "Save" }, t, poraui.Button { icon: .Some(.Check) }, Msg.Act)
        }
    }
}

priv fn on(mut s: Model, move msg: Msg, mut _cmds: ui.Cmds<Msg>) {
    match msg { .Act => s.on = !s.on }
}

/// Open this example.
pub fn main() -> u8 {
    provide { ui.WindowHost } {
        let model = Model { theme: poraui.theme.Theme.skin(.Dark, .BloodRed) }
        ui.app.run("PoraUI", 560.0, 480.0, move model, draw, on)
    }
}
```

On Linux, install host prerequisites and `wgpu-native` with:

```sh
python3 scripts/linux/setup.py
```

### Maintainer release builds & CI

Release verification runs through `scripts/ci/verify.py` (invoked by [`.github/workflows/ci.yml`](../../.github/workflows/ci.yml) and [`.github/workflows/release.yml`](../../.github/workflows/release.yml)).
