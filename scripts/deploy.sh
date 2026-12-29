#!/bin/sh
# Builds the frame program and copies it to the Pi's home folder.
# Usage: scripts/deploy.sh user@host [ssh options]
set -eu
[ $# -ge 1 ] || { echo "Usage: $0 user@host [ssh options]" >&2; exit 2; }
host=$1
shift
# Cargo reads the linker setting from the folder it runs in.
cd "$(dirname "$0")/../frame"
# Apple's ar can't make Linux libraries, so use LLVM's.
ar=$(command -v llvm-ar || echo "$(brew --prefix llvm)/bin/llvm-ar")
export AR_aarch64_unknown_linux_musl="$ar"
cargo build --release --locked --target aarch64-unknown-linux-musl
scp "$@" target/aarch64-unknown-linux-musl/release/epaper-frame "$host:epaper-frame.new"
ssh "$@" "$host" 'chmod +x epaper-frame.new && mv epaper-frame.new epaper-frame'
echo "Copied. Run it with: ./epaper-frame info"
