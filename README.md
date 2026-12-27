# E-ink photo frame

Shows photos on a Pimoroni Inky Impression 7.3" (Spectra 6), controlled from
Home Assistant. See [SPEC.md](SPEC.md) for the design. Phase 1, drawing a picture, works.

| Part | What it does |
| --- | --- |
| `crates/frame-core` | Picture format, and image conversion behind the `convert` feature |
| `crates/frame-pi` | Screen driver and the `frame-pi` command |

## Convert a photo, on a computer

```sh
cargo run --release -p frame-core --features convert -- photo.jpg
```

This writes `photo.epf` for the frame and `photo.preview.png` to look at.
JPEG, PNG and WebP work; HEIC doesn't yet.

## Set up the Pi

Use Raspberry Pi OS Lite, 64-bit. Add these lines at the end of
`/boot/firmware/config.txt`, then reboot:

```ini
[all]
dtparam=spi=on
dtparam=i2c_arm=on
dtoverlay=spi0-0cs
```

I2C also needs its kernel module loaded at start-up:

```sh
echo i2c-dev | sudo tee /etc/modules-load.d/i2c-dev.conf
```

The user needs to be in the `spi`, `i2c` and `gpio` groups. Only one program can
use the screen at a time.

## Draw a picture

```sh
rustup target add aarch64-unknown-linux-musl   # once
scripts/deploy.sh user@host
scp photo.epf user@host:
ssh user@host ./frame-pi info
ssh user@host ./frame-pi test-pattern
ssh user@host ./frame-pi draw photo.epf
```

## Test

```sh
cargo test --workspace --all-features
```

## Licence

[MIT](LICENSE). The screen driver is ported from
[Pimoroni's Inky library](https://github.com/pimoroni/inky), also
[MIT](LICENSE-PIMORONI).
