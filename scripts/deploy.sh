#!/bin/sh
# Builds frame-pi and copies it to the Pi's home folder.
# Usage: scripts/deploy.sh user@host [ssh options]
set -eu
[ $# -ge 1 ] || { echo "Usage: $0 user@host [ssh options]" >&2; exit 2; }
host=$1
shift
cd "$(dirname "$0")/.."
cargo build --release --locked -p frame-pi --target aarch64-unknown-linux-musl
scp "$@" target/aarch64-unknown-linux-musl/release/frame-pi "$host:frame-pi.new"
ssh "$@" "$host" 'chmod +x frame-pi.new && mv frame-pi.new frame-pi'
echo "Copied. Run it with: ./frame-pi info"
