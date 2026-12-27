# E-ink photo frame spec

The frame shows a new photo once or twice a day, and Home Assistant is the only thing its recipient ever uses to control it. This spec is written to be handed to Claude Code. Build one phase at a time and stop at each phase's check.

## Decided

- New code in Rust, replacing InkyPi
- No photo processing on the Pi: it receives finished pixels and draws them, so an ESP32 could replace it later
- Raspberry Pi Zero 2 W with the Pimoroni Inky Impression 7.3" (Spectra 6, 800x480, six colours)
- Horizontal, with the four buttons ignored because the IKEA frame hides them
- Home Assistant OS on the same home network
- One or two photos per day, at times set in a Home Assistant automation (9:00 and 18:00 to start with)
- The app only chooses and shows photos. When and why is left to automations, which can also ask for a particular photo
- Vertical photos shown whole, with white at the sides
- Two apps, one in Home Assistant and one on the Pi, in a new private GitHub repository that may be made public later

## Still open

Everything else here is a proposal. These choices change what gets built:

| Question | Proposal | Needed before |
| --- | --- | --- |
| Which photo sources? | Family photos, plus Wikipedia picture of the day | Phase 3 |
| Minimal Linux on the Pi, or an ESP32? | Decide once the frame works | Phase 4 |

## How it fits together

A small Rust app running on Home Assistant OS does all the photo work. The Pi runs a second, much smaller Rust program that only draws what it receives.

```text
Media folder ─┐
              ├─> Frame app (Home Assistant) <──MQTT via Mosquitto──> Pi app ──SPI──> Screen
Wikipedia ────┘        ^
                       └── MQTT ── Dashboard and schedule (Home Assistant)
```

- The Home Assistant app is packaged as a [custom app](https://developers.home-assistant.io/docs/apps/configuration), formerly called an add-on. It can read the media folder directly and gets its MQTT login from Home Assistant.
- The Pi needs only Wi-Fi details and an MQTT login. It never sees a photo file, a Home Assistant token or the internet.
- If Home Assistant is off, the current photo simply stays up. The screen needs no power to hold it.

## The message to the screen

The app sends each picture as one retained MQTT message of 192,008 bytes. Any device that can read this message can drive the frame.

| Bytes | Content |
| --- | --- |
| 0 to 3 | `EPF1`, the format name and version |
| 4 to 7 | CRC32 of the pixels, little-endian |
| 8 to 192,007 | Pixels, left to right and top to bottom, two per byte with the left pixel in the high four bits |

Pixel values are the screen's own codes: black 0, white 1, yellow 2, red 3, blue 5 and green 6.

- The frame compares the CRC with the last picture drawn and skips a repeat. A restart therefore doesn't refresh the screen.
- It can pass the pixels to the screen as they arrive, without holding the whole picture. If the CRC is wrong at the end, it doesn't refresh.
- It publishes a small retained status message: Ready, Updating or Problem, plus the CRC of the picture on screen.
- The app updates Current photo only after the frame confirms that CRC.

## What appears in Home Assistant

The app publishes one retained [device discovery](https://www.home-assistant.io/integrations/mqtt/#device-discovery-payload) message, so the frame shows up as a normal device with these entities:

| Entity | Type | What it does |
| --- | --- | --- |
| Current photo | `image` | Shows the photo now on the frame, as a JPEG |
| Next photo | `button` | Changes the photo now |
| Source | `select` | Surprise me, Family photos, or Wikipedia. The Family photos name is a setting |
| Show photo | `text` | Shows the named file from the `frame` folder, such as `special/rain.jpg` |
| Colour strength | `number` | 0 to 100%, 50% at first. Redraws the current photo 10 seconds after the last change |
| Status | `sensor` | Ready, Updating, or Problem |
| Photo info | `sensor` | Title, author and licence |
| Last changed | `sensor` | When the photo last changed |

- The recipient's dashboard shows only the current photo, Next photo and Source.
- A Home Assistant automation presses Next photo at the chosen times. Changing the schedule never touches the Pi.
- Photos in subfolders of `frame` never join the normal rotation. They appear only through Show photo, and stay until the next change.
- Use a last will message so Home Assistant shows the frame as unavailable when it goes offline.
- Send discovery again whenever Home Assistant announces a restart.
- Show the owner any Home Assistant change before applying it.

## Choosing and preparing a photo, in the Home Assistant app

**Choosing**

- A new family photo is shown at the next change, then joins the random pool.
- No photo repeats until the whole pool has been shown. Remember this across restarts.
- "Surprise me" picks at random from all sources.
- If a source fails, use a photo the app has saved. If nothing is available, leave the current photo up.

**Preparing**

- Apply the photo's rotation data (EXIF) before anything else.
- Crop horizontal photos to fill 800x480. Show vertical ones whole, with white at the sides.
- Convert to the six colours with Floyd-Steinberg dithering, as Pimoroni's driver does. Make saturation a setting.
- Offer a 180-degree rotation setting, in case the panel is mounted upside down.
- A refresh takes 20 to 35 seconds. Extra Next photo presses during a refresh count as one.

## Screen driver, on the Pi

Port Pimoroni's MIT-licensed [inky\_e673.py](https://github.com/pimoroni/inky/blob/main/inky/inky_e673.py) and keep its licence notice. The [paperwave](https://github.com/ikornaselur/paperwave) crate 0.2.0 has drivers only for other panels. This is the riskiest part, so it comes first.

| Signal | GPIO | Note |
| --- | --- | --- |
| Reset | 27 | Low for 30 ms, then high for 30 ms |
| Busy | 17 | Low means busy; input with pull-up |
| Data/command | 22 | Low for a command, high for data |
| Chip select | 8 | Driven by the program, not by the SPI driver |
| SPI | 10, 11 | Bus 0 at 10 MHz |

- Confirm the panel first by reading its EEPROM at I2C address `0x50`. Pimoroni's code uses this driver for display variants 22 and 26.
- Set `dtparam=spi=on`, `dtparam=i2c_arm=on` and `dtoverlay=spi0-0cs`. The last one frees GPIO 8.
- Each pixel is 4 bits, two per byte, so a full image is 192,000 bytes.
- Colour codes are black 0, white 1, yellow 2, red 3, blue 5 and green 6. Code 4 is skipped.
- Copy the start-up and refresh commands exactly, including the second `BTST2` value sent just before the refresh.
- Keep chip select low while sending the image in chunks, because Linux limits the size of one SPI transfer.
- Put a time limit on every busy wait, and report Problem if it expires.

Write the driver against Rust's `embedded-hal` interfaces, not Linux directly, so the same driver can be reused on an ESP32.

## Photo sources

Each source is a separate module behind one Rust trait, so adding or removing one leaves the rest alone.

**Family photos.** The owner uploads to a `frame` folder in Home Assistant's Media section. The app reads that folder directly, with read-only access.

- Uploading needs an administrator account, and each file can be at most 20 MB.
- Accept JPEG, PNG and WebP. iPhone HEIC files need an extra decoder, so skip them at first and say so in Status.

**Wikipedia.** Use the picture of the day from the [featured content API](https://api.wikimedia.org/wiki/Feed_API/Reference/Featured_content), choosing a random past date for variety.

- The response includes the image, a thumbnail, the author, the licence and a description. Handle days with no picture and days with a video.
- Send a generic User-Agent with no personal details.
- This has been checked against the documentation only. Make one real request before building on it, and confirm whether it needs an access token.

## Build phases

The frame can be given after phase 3. Phase 4 is optional and changes only what is inside the frame.

### Phase 1: draw one picture

Use a second SD card with Raspberry Pi OS Lite, 64-bit. The InkyPi card stays untouched as a way back, and the two programs never compete for the screen.

- [ ] On a computer, a command turns a photo into the 192,008-byte picture file and a PNG preview
- [ ] On the Pi, a command reads the EEPROM and prints the panel type
- [ ] A test pattern shows all six colours correctly
- [ ] The Pi draws picture files made from a horizontal and a vertical photo, the right way up

### Phase 2: connect to Home Assistant

This needs the Mosquitto broker app and a separate MQTT user for the frame. Ask the owner before installing or changing anything in Home Assistant.

- [ ] The frame appears by itself as one device with all eight entities
- [ ] Next photo works from a phone, and Current photo matches the frame
- [ ] The schedule changes the photo at the chosen times
- [ ] Everything recovers after restarting the Pi, the app, the broker or Home Assistant
- [ ] Restarting the Pi doesn't redraw a picture already on the screen

### Phase 3: photo sources and daily use

- [ ] A photo uploaded by the owner appears at the next change
- [ ] Wikipedia works, including a day with no usable picture
- [ ] With the internet off, saved photos still rotate
- [ ] The frame runs for a week with nobody touching it

### Phase 4: simplify what's inside the frame

Choose one. Both use the same message, so nothing changes in Home Assistant.

|  | Minimal Linux on the Pi | ESP32 instead of the Pi |
| --- | --- | --- |
| New hardware | None | An ESP32 board, wired to the screen's 40-pin connector |
| System to maintain | A custom Linux image | No Linux |
| New code | Image, updates and Wi-Fi setup | Wi-Fi, MQTT and pins; the driver is reused |

**If minimal Linux:** use Buildroot, starting from [raspberrypizero2w\_64\_defconfig](https://github.com/buildroot/buildroot/blob/master/configs/raspberrypizero2w_64_defconfig), with a read-only system. Keep settings on a small separate partition. For updates, keep two copies of the system and switch with `tryboot`, which [Raspberry Pi says](https://github.com/raspberrypi/documentation/blob/master/documentation/asciidoc/computers/raspberry-pi/bootflow-eeprom.adoc) all models support. Prove that on this board first, because it hasn't been tested with Buildroot.

**If ESP32:** Espressif's [MQTT library](https://github.com/espressif/esp-mqtt/blob/master/include/mqtt_client.h) delivers long messages in pieces, which suits passing pixels straight to the screen. This hasn't been tested with this screen, so start with a test pattern on a loose board.

Checks for either one:

- [ ] Pulling the power 20 times, including during a refresh, never stops it starting
- [ ] A deliberately broken update returns to the previous version by itself
- [ ] After 10 minutes without Wi-Fi, the frame opens its own setup network and draws the instructions on the screen

## Rules for the code

- Use one repository with three parts: shared code (message format and image conversion), the Home Assistant app, and the Pi program with its driver.
- The Pi program must not depend on any image library.
- Everything except the driver must be testable on a computer.
- Raise the packet limit in both programs. The Rust library `rumqttc` stops at 10 KB by default, and the picture is 192 KB.
- Process one photo at a time and reject images above 50 megapixels, so the app can't exhaust Home Assistant's memory.
- Keep passwords, personal photos, names and home network details out of Git and logs from the first commit, because the repository may become public. Use made-up examples and freely licensed test photos.
- Write saved state to a temporary file and rename it, so a power cut can't leave it half written.
- Proposed licence: MIT, the same as Pimoroni's driver. Keep Pimoroni's copyright notice with the ported code.
