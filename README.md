# E-ink photo frame

Shows photos on a Pimoroni Inky Impression 7.3" (Spectra 6), controlled from
Home Assistant. See [SPEC.md](SPEC.md) for the design.

Phase 1, drawing a picture, works. Phase 2, discovery, pairing and control from
Home Assistant, is being tested.

| Part | What it does |
| --- | --- |
| `custom_components/epaper_frame` | Home Assistant integration, in Python |
| `frame` | Frame program, in Rust |
| `packaging/pi` | Service file that starts the frame program |
| `scripts` | Convert a photo on a computer, and copy the frame program to the Pi |
| `tests` | Python tests, which also run the real frame program with a simulated screen |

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

## Install the frame program

Building it on a Mac needs LLVM, for its `llvm-ar`:

```sh
brew install llvm
rustup target add aarch64-unknown-linux-musl
scripts/deploy.sh user@host
scp packaging/pi/epaper-frame.service user@host:
```

Then, on the Pi:

```sh
sudo install -m 755 epaper-frame /usr/local/bin/
sudo install -m 644 epaper-frame.service /etc/systemd/system/
sudo systemctl enable --now epaper-frame
```

The frame shows a pairing code after about 30 seconds.

## Install the integration

This needs Home Assistant 2026.10 or later.

1. Copy `custom_components/epaper_frame` to the `custom_components` folder in Home
   Assistant's configuration folder, and restart Home Assistant.
2. Create a folder called `frame` in Home Assistant's media folder. The **Media**
   page can't create folders, so use SSH or Samba. With Home Assistant OS:
   `ssh root@homeassistant.local mkdir -p /media/frame/special`. Then open the
   folder in **Media** and upload photos to it (JPEG, PNG or WebP). Photos in
   subfolders only appear when you ask for them.
3. Open **Settings > Devices & services**. The frame appears as discovered. If it
   doesn't, add **E-paper photo frame** and type its address.
4. Type the code that is on the frame.

### Change the photo on a schedule

```yaml
alias: "Photo frame: daily photos"
triggers:
  - trigger: time
    at: ["09:00:00", "18:00:00"]
actions:
  - action: button.press
    target:
      entity_id: button.photo_frame_1a2b_next_photo
```

### Show a particular photo

It stays until the next change.

```yaml
alias: "Photo frame: rain"
triggers:
  - trigger: state
    entity_id: weather.home
    to: rainy
actions:
  - action: epaper_frame.show_photo
    target:
      entity_id: image.photo_frame_1a2b_current_photo
    data:
      photo: special/rain.jpg
```

### Pair again

If Home Assistant was lost or replaced, plug the frame in and unplug it four times,
leaving it on for about 30 seconds each time. Then plug it in again and leave it on.
It shows a new code for 10 minutes. If nobody uses it, the old pairing comes back.

## Try it without a screen

`simulate` works like the real frame, but saves pictures to a folder. The current
code is in a file called `code` there.

```sh
cd frame
mkdir -p /tmp/screen
STATE_DIRECTORY=/tmp/frame-state cargo run -- simulate /tmp/screen
```

## Draw a picture without Home Assistant

This needs Python with Pillow on the computer. The `epaper-frame` service must be
stopped, because only one program can use the screen.

```sh
scripts/convert.py photo.jpg     # writes photo.epf and photo.preview.png
scp photo.epf user@host:
ssh user@host ./epaper-frame info
ssh user@host ./epaper-frame test-pattern
ssh user@host ./epaper-frame draw photo.epf
```

## Test

This needs Python 3.14, as Home Assistant does.

```sh
python3.14 -m venv .venv
.venv/bin/pip install uv
.venv/bin/uv pip install --python .venv/bin/python -r requirements-test.txt
.venv/bin/python -m pytest
(cd frame && cargo test)
```

## Licence

[MIT](LICENSE). The screen driver and colour palettes come from
[Pimoroni's Inky library](https://github.com/pimoroni/inky), also
[MIT](LICENSE-PIMORONI).
