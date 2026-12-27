# E-ink photo frame

Shows photos on a Pimoroni Inky Impression 7.3" (Spectra 6), controlled from
Home Assistant. See [SPEC.md](SPEC.md) for the design.

Phase 1, drawing a picture, works. Phase 2, discovery, pairing and control
from Home Assistant, is next, so there is nothing to install in Home Assistant yet.

| Part | What it does |
| --- | --- |
| `custom_components/epaper_frame` | Home Assistant integration, in Python. For now, only photo conversion |
| `frame` | Frame program, in Rust: screen driver, and commands to draw a picture |
| `scripts` | Convert a photo on a computer, and copy the frame program to the Pi |
| `tests` | Python tests, and the example file that both sides are tested with |

## Convert a photo, on a computer

This needs Python 3.14, as Home Assistant does.

```sh
python3.14 -m venv .venv
.venv/bin/pip install -r requirements-test.txt
.venv/bin/python scripts/convert.py photo.jpg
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
ssh user@host ./epaper-frame info
ssh user@host ./epaper-frame test-pattern
ssh user@host ./epaper-frame draw photo.epf
```

## Test

```sh
.venv/bin/python -m pytest
(cd frame && cargo test)
```

## Licence

[MIT](LICENSE). The screen driver and colour palettes come from
[Pimoroni's Inky library](https://github.com/pimoroni/inky), also
[MIT](LICENSE-PIMORONI).
