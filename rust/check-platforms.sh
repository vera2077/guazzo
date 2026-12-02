#!/usr/bin/env bash
# Type-check the native app for the non-host platforms. Runtime installers still
# need a real OS; this proves the code and dependency graph compile.
set -euo pipefail
cargo check -p guazzo-app --target x86_64-unknown-linux-gnu
cargo check -p guazzo-app --target x86_64-apple-darwin
