## What and why

<!-- What does this change, and why? Link the issue if there is one. -->

## Breaking change?

<!-- Does an existing installation, API client or compose file need an action after this change?
     If yes: add the `breaking-change` label, put `!` in the title (`feat(search)!: …`) and add an
     entry under "Non publié" in docs/UPGRADING.md saying what to do. Otherwise write "No". -->

## Checklist

- [ ] `cargo fmt`, `cargo clippy` and `cargo test --workspace` pass
- [ ] `cd web && npm run check && npm run build` pass
- [ ] `scripts/smoke.sh` passes against a running API (for API changes)
- [ ] New source files start with the SPDX / copyright header
- [ ] Docs updated (README, docs/API.md, docs/ARCHITECTURE.md) when behaviour changes
- [ ] Breaking change: `breaking-change` label, `!` in the title and an entry in docs/UPGRADING.md (or none)
- [ ] No secret, password or personal data in the diff
