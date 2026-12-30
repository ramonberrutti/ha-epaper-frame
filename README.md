# E-ink photo frame

Shows photos on a Pimoroni Inky Impression 7.3" (Spectra 6), controlled from
Home Assistant. See [SPEC.md](SPEC.md) for the design.

Give it a photo from an automation, a script or a dashboard, and it fits the photo
to the screen, converts it to six colours and draws it. What to show, and when, is
up to you.

This is a personal project, made for one frame. Before you use it, note that:

- Wi-Fi setup from a phone has been tested only with a simulated network, not yet on a
  real frame.
- Pairing uses the [`spake2`](https://github.com/RustCrypto/PAKEs/tree/master/spake2)
  library, which has never had an independent security audit.

| Part | What it does |
| --- | --- |
| `custom_components/epaper_frame` | Home Assistant integration, in Python |
| `frame` | Frame program, in Rust |
| `packaging/pi` | Files that start the frame program and let it change the Wi-Fi |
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
scp packaging/pi/* user@host:
```

Then, on the Pi:

```sh
sudo install -m 755 epaper-frame /usr/local/bin/
sudo install -m 644 epaper-frame.service /etc/systemd/system/
sudo install -m 644 epaper-frame.rules /etc/polkit-1/rules.d/
sudo install -D -m 644 epaper-frame-sysusers.conf /etc/sysusers.d/epaper-frame.conf
sudo install -m 644 epaper-frame-dnsmasq.conf /etc/NetworkManager/dnsmasq-shared.d/epaper-frame.conf
sudo systemd-sysusers
sudo systemctl enable epaper-frame
sudo systemctl restart epaper-frame
```

The frame shows a pairing code after about 30 seconds.

## Install the integration

This needs Home Assistant 2026.10 or later.

1. With [HACS](https://hacs.xyz), open its three-dot menu, choose **Custom
   repositories**, and add `https://github.com/ramonberrutti/ha-epaper-frame` as an
   **Integration**. Then download **E-paper photo frame**, and restart Home Assistant.

   Without HACS, copy `custom_components/epaper_frame` to the `custom_components`
   folder in Home Assistant's configuration folder, and restart it.
2. Open **Settings > Devices & services**. The frame appears as discovered. If it
   doesn't, add **E-paper photo frame** and type its address.
3. Type the code that is on the frame.

## Show a photo

Use the **Show photo** action (`epaper_frame.show_photo`) in an automation or a
script. It needs the frame's `image` entity and a JPEG, PNG or WebP photo of at most
50 MB. The photo stays until you ask for another one.

In the editor, choose the photo from **Media**, where you can also upload one. In
YAML, `photo` can be any of these:

| Photo | Example |
| --- | --- |
| A file in Media | `media-source://media_source/local/rain.jpg` |
| What an `image` entity shows | `media-source://image/image.radar` |
| What a camera sees now | `media-source://camera/camera.garden` |
| A path in a folder that Home Assistant may read, such as `/media` | `/media/rain.jpg` |

### When something happens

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
      photo: /media/rain.jpg
```

### A random photo twice a day

Home Assistant's [folder sensor](https://www.home-assistant.io/integrations/folder/)
lists the photos. Add this to `configuration.yaml`, and restart Home Assistant:

```yaml
sensor:
  - platform: folder
    folder: /media/frame
    filter: "*.jpg"
```

Create the folder first, for example with
`ssh root@homeassistant.local mkdir -p /media/frame`, because the **Media** page
can't. Then add this automation, which avoids the photo that is already there:

```yaml
alias: "Photo frame: random photo"
triggers:
  - trigger: time
    at: ["09:00:00", "18:00:00"]
actions:
  - action: epaper_frame.show_photo
    target:
      entity_id: image.photo_frame_1a2b_current_photo
    data:
      photo: >
        {{ state_attr('sensor.frame', 'file_list')
           | reject('eq', state_attr('sensor.photo_frame_1a2b_photo_info', 'photo'))
           | list | random }}
```

### A picture from Wikipedia

Home Assistant can fetch Wikipedia's picture of the day by itself. Add this to
`configuration.yaml`, and restart Home Assistant. It picks a random day from about the
last eight years. For today's picture, use `now()` without the `timedelta` part.

```yaml
rest:
  - resource_template: >-
      https://api.wikimedia.org/feed/v1/wikipedia/en/featured/{{
      (now() - timedelta(days=range(3000) | random)).strftime('%Y/%m/%d') }}
    headers:
      User-Agent: Home Assistant photo frame
    scan_interval: 86400
    timeout: 30
    sensor:
      - name: Wikipedia picture
        value_template: >-
          {{ (value_json.image.description.text
              if value_json.image is defined else 'None')[:250] }}
        json_attributes_path: "$.image"
        json_attributes: [title, thumbnail, artist, license]

template:
  - image:
      - name: Wikipedia picture
        url: "{{ (state_attr('sensor.wikipedia_picture', 'thumbnail') or {}).source }}"
```

`image.wikipedia_picture` then holds the picture, and its sensor the description, author
and licence. This automation gets another one and shows it:

```yaml
alias: "Photo frame: Wikipedia"
triggers:
  - trigger: time
    at: "12:00:00"
actions:
  - action: homeassistant.update_entity
    data:
      entity_id: sensor.wikipedia_picture
  - delay: 15
  - action: epaper_frame.show_photo
    target:
      entity_id: image.photo_frame_1a2b_current_photo
    data:
      photo: media-source://image/image.wikipedia_picture
```

If there is no usable picture or no internet, the action fails and the current photo
stays.

## If something changes at home

### New Wi-Fi

Plug the frame in and wait. If the Wi-Fi it knows doesn't work for 5 minutes, it opens
its own network and shows how to join it with a phone. A page opens there to choose
the new Wi-Fi. If nobody does so within 10 minutes, the last photo comes back. Plug
the frame in again for another chance. It stays paired.

### New Home Assistant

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
