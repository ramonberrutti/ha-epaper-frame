# E-ink photo frame

Shows photos on a Pimoroni Inky Impression 7.3" (Spectra 6), controlled from
Home Assistant. See [SPEC.md](SPEC.md) for the design. Phase 1, drawing a picture, works.
Phase 2, connecting to Home Assistant, is being tested.

| Part | What it does |
| --- | --- |
| `crates/frame-core` | Picture format, and image conversion behind the `convert` feature |
| `crates/frame-app` | Home Assistant app that chooses and prepares photos |
| `crates/frame-pi` | Screen driver and the `frame-pi` program |
| `photo_frame` | Packaging for the Home Assistant app |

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

## Run the frame as a service

The frame needs its own MQTT login. Copy `packaging/pi` to the Pi, then:

```sh
sudo install -m 755 frame-pi /usr/local/bin/
sudo install -m 600 frame-pi.env.example /etc/frame-pi.env
sudo nano /etc/frame-pi.env
sudo install -m 644 frame-pi.service /etc/systemd/system/
sudo systemctl enable --now frame-pi
```

## Install the Home Assistant app

See [photo_frame/DOCS.md](photo_frame/DOCS.md) for how to use it.

- **From GitHub:** add this repository's address under Settings > Apps > App
  store > Repositories. The repository and its published image must be public.
  Pushing a tag such as `v0.1.0` publishes the image.
- **By hand:** run `scripts/package-app.sh`, copy `target/local-app/photo_frame`
  to the `local_apps` folder in Home Assistant, and check the store for updates.

## Test

```sh
cargo test --workspace --all-features
```

The end-to-end tests also need Mosquitto:

```sh
cargo build --workspace
cargo test -p frame-app --test end_to_end -- --ignored
```

## Licence

[MIT](LICENSE). The screen driver is ported from
[Pimoroni's Inky library](https://github.com/pimoroni/inky), also
[MIT](LICENSE-PIMORONI).
