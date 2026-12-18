#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
case "$(uname)" in
    Darwin | MINGW*)
        # The program there, which an everyday build leaves out (crates/shared).
        cargo clippy -p fades-shared --features program -- -D warnings
        ;;
esac
cargo test --workspace --no-fail-fast

# The older BACKSPN_ names are read too (crates/formats/src/env.rs).
if [[ -n "${FADES_NML:-}${BACKSPN_NML:-}${FADES_TRANSIENTS:-}${BACKSPN_TRANSIENTS:-}" ]]; then
    cargo test --workspace --release -- --ignored --nocapture
fi
