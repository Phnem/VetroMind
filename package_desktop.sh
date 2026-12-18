#!/usr/bin/env bash
# Build a native installer on the target OS. JDK 17+, Rust and Android SDK 35.
set -euo pipefail
cd "$(dirname "$0")"
case "$(uname -s)" in
    Linux) package=packageDeb ;;
    Darwin) package=packageDmg ;;
    *) echo "Use the Gradle MSI task on Windows." >&2; exit 2 ;;
esac
cargo test --locked --manifest-path core-daemon/Cargo.toml
cargo build --locked --release --manifest-path core-daemon/Cargo.toml
export VETRO_HOSTD="${CARGO_TARGET_DIR:-$PWD/core-daemon/target}/release/vetro-hostd"
test -x "$VETRO_HOSTD"
cd app-kmp
bash gradlew :composeApp:desktopTest :composeApp:createDistributable ":composeApp:$package"
host="$(find composeApp/build/compose/binaries/main/app -type f -name vetro-hostd -print -quit)"
test -x "$host"
cmp "$VETRO_HOSTD" "$host"
echo "Verified bundled host: $host"
