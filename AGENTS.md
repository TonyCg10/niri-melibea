# AGENTS.md — niri fork for Melibea

This repository is upstream niri at `81367d1c` (2026-12-03, merged in U10)
plus `531038d8` (grab-mouse-when-focused), with the changes
Melibea needs in the compositor: native minimization, focus-responsive widths,
the ruler's support and M12's suspended windows. It is GPL-3.0-or-later and
separate from the MIT Melibea repository at `../MELIBEA`, whose `AGENTS.md`
and `ROADMAP.md` say what each fork change is for. Speak to the author in
Spanish; commit subjects are English.

## Before acting

- Search the code with `rg`.
- The fork's own notes: `MELIBEA-NATIVE-MINIMIZATION.md`. Upstream's
  documentation is in `docs/wiki/`.
- Keep the diff against upstream small: do not reformat or add headers to
  upstream files. A new file of the fork starts with a `//!` line that says
  what it is.

## Checks and the live session

```sh
cargo +nightly fmt --all --check
cargo clippy --all-targets -- -D warnings
cargo test
```

Formatting needs nightly, as CI does: `rustfmt.toml` orders imports with
nightly-only options that stable ignores.

- Test in a nested niri; never restart the author's niri or touch the live
  config without a request, and never `pkill -f niri` from a tool shell.
- `scripts/install.sh` installs into `~/.local/lib/celestina/niri`; it takes
  effect at the next login.
- No commit or push without the author's request.
