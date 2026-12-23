# Vendored crates

## parley_engine 0.12.0

Unmodified upstream (Apache-2.0 OR MIT, https://github.com/linebender/parley) except:

- `complex-scripts` is now a no-op; the dictionary code moved behind a new `complex-scripts-dictionaries` feature (5 `cfg`s in `src/analysis.rs`).
- Why: Slint 1.19 always enables `complex-scripts`, which links ~3 MB of ICU line/word-break dictionaries (CJK, Thai, Lao, Khmer, Burmese). The app shrinks from 8.7 MB to 5.6 MB.
- Cost: line breaks in those scripts use plain UAX #14 rules (no dictionary). Only wrapped labels are affected.
- Drop the `[patch.crates-io]` entry in the root `Cargo.toml` to undo. Re-vendor on Slint/parley upgrades.
