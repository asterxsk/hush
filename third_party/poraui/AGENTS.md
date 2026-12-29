# PoraUI contributor guide

Pora.UI is a single consolidated repository with its canonical core in Blood and compatibility bindings for Rune and GPUI under one design system (Gallery White + Pora Crimson default theme, with Poracode indigo built in as a preset):

- `bindings/blood/` — Blood 0.0.25 packages (`poraui.core`, `poraui.theme`, `poraui`, `poraui.scene`, `poraui.capture`, `poraui.terminal`). See [`bindings/blood/docs/agents/workflow.md`](bindings/blood/docs/agents/workflow.md).
- `bindings/rune/` — Rust 1.101 Rune crate (`poraui-rune`). See [`bindings/rune/AGENTS.md`](bindings/rune/AGENTS.md).
- `bindings/gpui/` — Rust 1.101 GPUI workspace (`poraui-gpui-*`). See [`bindings/gpui/AGENTS.md`](bindings/gpui/AGENTS.md).
- `baselines/` — Approved PoraUI visual screenshot baselines (`baselines/blood`, `baselines/rune`, `baselines/gpui`).

## Guardrails

- Run `python3 scripts/check_brand_guard.py` before pushing; legal third-party notices belong strictly in `LICENSE`, `NOTICE`, and existing source copyright headers.
- Run `python3 scripts/check_baselines.py` to validate committed visual baselines.
- Cap test concurrency (`--test-threads=4` for Cargo, `BLOOD_JOBS=2 BLOOD_THREADS=2` for Blood) when running multiple suites locally.
- Preserve existing unrelated user edits (`git status --short`).
