## Summary

<!-- Describe what this PR changes and why. -->

## Related Issue

<!-- Fixes #... (if applicable) -->

## Platforms Tested

- [ ] Windows (`x86_64`)
- [ ] macOS (`arm64` / `x86_64`)
- [ ] Linux (`x86_64` / `aarch64`)

## Checklist

- [ ] Frontend builds cleanly (`cd frontend && npm run build`)
- [ ] Rust builds/checks cleanly without new warnings
- [ ] Platform-specific code is properly gated with `#[cfg(target_os = "...")]`
- [ ] `README.md` or docs updated if user-facing behavior changed
