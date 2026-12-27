#!/bin/sh
# Builds the Home Assistant app's programs into photo_frame/bin, and a copy of
# the app in target/local-app/photo_frame that can be installed without GitHub.
set -eu
cd "$(dirname "$0")/.."
for pair in arm64:aarch64 amd64:x86_64; do
  target="${pair#*:}-unknown-linux-musl"
  cargo build --release --locked -p frame-app --target "$target"
  mkdir -p "photo_frame/bin/${pair%:*}"
  cp "target/$target/release/frame-app" "photo_frame/bin/${pair%:*}/"
done
rm -rf target/local-app
mkdir -p target/local-app
cp -R photo_frame target/local-app/
# Without an image to download, Home Assistant builds the app itself.
grep -v '^image:' photo_frame/config.yaml > target/local-app/photo_frame/config.yaml
echo "Ready: target/local-app/photo_frame"
