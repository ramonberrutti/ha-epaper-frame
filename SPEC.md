# E-ink photo frame spec

The frame shows a new photo once or twice a day, and Home Assistant is the only thing its recipient ever uses to control it. This spec is written to be handed to Claude Code. Build one phase at a time and stop at each phase's check.

## Decided

- Two parts: a Home Assistant integration in Python, and a new frame program in Rust that replaces InkyPi
- They talk over HTTPS on the home network, with no MQTT and no broker. After pairing, each side accepts only the other's certificate (mutual TLS)
- Home Assistant finds the frame by itself, and a code shown on the screen pairs them
- All photo processing happens in Home Assistant. The frame only draws finished pixels, so an ESP32 could replace the Pi later
- Raspberry Pi Zero 2 W with the Pimoroni Inky Impression 7.3" (Spectra 6, 800x480, six colours)
- Horizontal, with the four buttons ignored because the IKEA frame hides them
- Vertical photos shown whole, with white at the sides
- Home Assistant OS, with one or two photos per day, at times set in a Home Assistant automation (9:00 and 18:00 to start with)
- The integration only chooses and shows photos. When and why is left to automations, which can also ask for a particular photo
- The integration is called `epaper_frame`
- One new private GitHub repository that may be made public later
- Recovery without buttons: plugging the frame in and out starts pairing mode, and a missing Wi-Fi starts Wi-Fi setup. If nobody uses them, the old settings come back

## Still open

Everything else here is a proposal. These choices change what gets built:

| Question | Proposal | Needed before |
| --- | --- | --- |
| Which photo sources? | Family photos, plus Wikipedia picture of the day | Phase 3 |
| Minimal Linux on the Pi, or an ESP32? | Decide once the frame works | Phase 4 |

## How it fits together

The integration runs inside Home Assistant and does all the work with photos. The frame announces itself, receives finished pixels and draws them.

```mermaid
flowchart LR
  subgraph HA[Home Assistant OS]
    M[Media folder] --> I[Frame integration, Python]
    I <--> D[Dashboard]
  end
  W[Wikipedia] --> I
  subgraph F[Raspberry Pi, or ESP32]
    P[Frame program, Rust] -- SPI --> S[Inky Impression 7.3]
  end
  I <-- HTTPS --> P
```

- Home Assistant always starts the conversation after pairing. The frame never needs Home Assistant's address, a Home Assistant login or the internet.
- The frame needs only the home Wi-Fi details. They're set on the SD card at first, and from phase 3 through the frame's own setup page.
- If Home Assistant is off, the current photo simply stays up. The screen needs no power to hold it.

## Finding and pairing the frame

Pairing is done once. The code proves that the person adding the frame can see it.

```mermaid
sequenceDiagram
  participant U as Owner
  participant H as Home Assistant
  participant F as Frame
  Note over F: Not paired, so shows a code
  F->>H: Announces itself (mDNS)
  H->>U: New device found
  U->>H: Types the code
  H->>F: POST /pair/start, SPAKE2 message
  F->>H: SPAKE2 message
  Note over H,F: Both now have the same secret key
  H->>F: POST /pair/finish, certificate and proof
  F->>H: Frame's proof, both certificates saved
  H->>F: PUT /image, over mutual TLS
  Note over F: The photo replaces the code
```

### How discovery works

The frame announces itself with mDNS, the same method printers and Chromecasts use. Home Assistant already listens for these announcements.

1. The frame announces a service called `_epaper-frame._tcp.local.` and includes its port, 8080 by default, so the program doesn't need administrator rights.
2. The announcement carries its ID, name, model, API version and whether it is open for pairing. It never contains the code.
3. The integration's `manifest.json` lists that service name under [`zeroconf`](https://developers.home-assistant.io/docs/creating_integration_manifest#zeroconf). Home Assistant then shows the frame as discovered in **Settings > Devices & services**.
4. The ID is random, created at the first start and saved. Home Assistant uses it to recognise the frame, so a new network address is picked up automatically.

- The integration must be installed first, because it tells Home Assistant which service to look for.
- Discovery works only within one network. Guest Wi-Fi or separate network segments usually block it.
- Setup must therefore also accept an address typed by hand.

### How the pairing code works

1. While it isn't paired, the frame shows its name, a random six-digit code and one line of instructions.
2. Home Assistant asks for the code. It connects over TLS and notes the frame's certificate.
3. Both sides use SPAKE2 to turn the code into the same secret key. The code itself is never sent.
4. Home Assistant sends its own certificate, created for this frame only, with a proof made from that key. The proof covers both certificates.
5. The frame checks the proof, closes pairing and answers with its own proof. It holds the new certificate for 60 seconds, without saving it yet.
6. Home Assistant checks that proof and saves the frame's certificate.
7. Home Assistant reconnects with mutual TLS. Pairing counts as finished only when that works, and then the frame saves the certificate. If it doesn't happen in time, the frame shows a new code, so a lost answer can't leave it paired with nobody.
8. The first photo replaces the code on the screen.

- After five wrong codes, the frame creates a new code and redraws the screen. A code works only once it is on the screen.
- Removing the frame from Home Assistant unpairs it, and it shows a new code.
- The pairing screen uses digits and text stored in the program as simple bitmaps, so the frame needs no font or image library.

### Why SPAKE2 protects the code

SPAKE2 lets two devices confirm they know the same short code without revealing it. [Matter](https://docs.silabs.com/matter/2.2.2/matter-fundamentals-security) uses a close relative, SPAKE2+, for the same job.

- **Listening doesn't help.** Each side mixes the code with a large random number before sending anything. The messages can't be used to test codes later.
- **Each guess costs one attempt.** Someone in the middle must guess the code live, and the frame makes a new code after five failures.
- **Swapped certificates are caught.** The proofs cover both certificates, so replacing either one makes the check fail.
- **The "+" isn't needed.** It protects a code stored for years on a device. This code is random and used once.

Implementation details:

- Use [`spake2`](https://pypi.org/project/spake2/) 0.9 in Python and [`spake2`](https://github.com/RustCrypto/PAKEs/tree/master/spake2) 0.4 in Rust, both with the default Ed25519 group. Home Assistant is side A with identity `home-assistant`, and the frame is side B with identity `frame`.
- From the SPAKE2 key, derive one 32-byte key per direction with HKDF-SHA256, using the labels `ha confirm` and `frame confirm`.
- Each proof is an HMAC-SHA256 over Home Assistant's certificate and then the frame's, both in DER form. Put each certificate's length before it as four big-endian bytes.
- Each side uses the certificate it actually saw or received, and compares proofs in constant time.
- Allow one pairing attempt at a time, and drop it after 60 seconds.

The two libraries were tested with each other using this method. The right code paired. A wrong code was refused, and so was the right code with a swapped certificate. The Rust library's authors say it has never had an independent security audit, which is accepted for a home photo frame.

### How mutual TLS works after pairing

Both sides prove who they are on every connection, and everything between them is encrypted. There is no password or shared key to send.

- **Frame:** accepts only the certificate saved during pairing. Any other device is refused before it can send a request.
- **Home Assistant:** accepts only the frame's saved certificate. If a different one answers, it sends nothing and asks to pair again.
- **Certificates:** each side creates its own self-signed one, so no certificate authority or outside service is needed. The frame makes its at first start. Private keys never leave the device that made them.
- **Dates:** make certificates valid from 2000 to 2099 and never reject one because of the clock. The Pi and ESP32 don't keep the time while unplugged, and trust comes from the saved certificate.
- **Backups:** Home Assistant's private key is stored with the integration's settings, so a restored backup still works with the frame.
- **Reset:** unpairing deletes the saved certificate and creates a new one for the frame.

Pairing with SPAKE2 is what makes these saved certificates trustworthy from the first connection.

The Python side was tested with the `aiohttp` and `cryptography` versions Home Assistant uses. The paired client could send a picture, while a client with no certificate, one with the wrong certificate and a fake frame were all refused. The Rust side passes the same tests, run against Home Assistant's own code.

## Recovering without buttons

Unplugging the frame and plugging it in again is the only control anyone needs. Nothing old is deleted until the new settings are proven to work.

```mermaid
flowchart TD
  A[Plugged in] --> B{Wi-Fi works in 5 minutes?}
  B -- yes --> C{Fifth quick start in a row?}
  B -- no --> D[Wi-Fi setup: code on screen, 10 min]
  C -- no --> E[Normal use]
  C -- yes --> G[Pairing mode: code on screen, 10 min]
  D -- new Wi-Fi --> C
  G -- paired --> E
  D -- not used --> H[Old settings and last photo come back]
  G -- not used --> H
```

### Wi-Fi setup

This handles a new router, a new network name or a changed password.

1. After it is plugged in, the frame tries the saved Wi-Fi for 5 minutes. A missing network and a refused password are treated the same way.
2. If that fails, it opens its own Wi-Fi network. The screen shows the network name, a random eight-digit password and a QR code for joining with a phone.
3. The phone opens a small page to choose the home Wi-Fi and type its password.
4. The frame tries the new Wi-Fi. If it works, it replaces the old one. If not, the page asks again.
5. If nobody finishes within 10 minutes, the frame goes back to the saved Wi-Fi and redraws the last photo.

- This starts only after plugging in. If Wi-Fi disappears while the frame is running, the photo stays up and the frame keeps trying quietly.
- It happens once per start. After a power cut, a slow router therefore causes at most one setup screen, and the photo comes back by itself.
- A frame with no saved Wi-Fi stays in setup until it gets one.
- Changing the Wi-Fi doesn't affect pairing. Home Assistant finds the frame again by its ID.

### Pairing mode

This handles a lost or replaced Home Assistant.

1. Plug the frame in and unplug it four times, each time within a minute, then plug it in a fifth time and leave it on.
2. The frame shows a new pairing code for 10 minutes.
3. If a new pairing succeeds, it replaces the old one. If not, the old pairing and the last photo come back.

- Any start that lasts over a minute resets the count.
- The frame counts a start only once its program runs. On Raspberry Pi OS, wait about 30 seconds before unplugging it.
- The old Home Assistant can't control the frame during those 10 minutes, but its pairing isn't deleted.
- If the Wi-Fi is also missing, Wi-Fi setup comes first and pairing mode follows.
- Anyone who can unplug the frame can start this. That is accepted, because they are already in the house.

## Changing the photo

This runs whenever a person or an automation presses Next photo. The `epaper_frame.show_photo` action does the same with a named photo.

```mermaid
sequenceDiagram
  participant S as Photo source
  participant H as Home Assistant
  participant F as Frame
  Note over H: Next photo pressed
  H->>S: Asks for the next photo
  S->>H: Photo file
  Note over H: Fits it, converts to six colours
  H->>F: PUT /image
  F->>H: Received without errors
  Note over F: Draws it in 20 to 35 seconds
  H->>F: GET /status
  F->>H: Ready, showing this photo
  Note over H: Updates Current photo
```

- While the frame is drawing, Home Assistant checks the status every 3 seconds. Otherwise it checks once a minute.
- If the frame was off or missed a picture, Home Assistant sends the current one when it returns.

## Requests the frame answers

| Request | When it's allowed | What it does |
| --- | --- | --- |
| `GET /info` | Before pairing, or paired | ID, name, model, screen size, API version, and whether it is paired |
| `POST /pair/start` | Only before pairing | Exchanges the two SPAKE2 messages |
| `POST /pair/finish` | Only before pairing | Checks Home Assistant's proof, saves its certificate and returns the frame's proof |
| `GET /status` | Only paired | Ready, Updating or Problem, plus the CRC of the picture on screen |
| `PUT /image` | Only paired | Receives a picture and starts drawing it |
| `DELETE /pair` | Only paired | Forgets the certificate and shows a new code |

"Paired" means the connection used Home Assistant's saved certificate. Once paired, the frame refuses every other connection. Use status 403 for a wrong proof, 400 for a damaged picture, and 409 if the frame is still drawing.

## The picture format

The body of `PUT /image` is always 192,008 bytes. Any device that can read it can drive the frame.

| Bytes | Content |
| --- | --- |
| 0 to 3 | `EPF1`, the format name and version |
| 4 to 7 | CRC32 of the pixels, little-endian |
| 8 to 192,007 | Pixels, left to right and top to bottom, two per byte with the left pixel in the high four bits |

Pixel values are the screen's own codes: black 0, white 1, yellow 2, red 3, blue 5 and green 6.

- The CRC detects damage and also identifies the picture. If it matches the picture on screen, the frame answers success without redrawing.
- The frame can pass the pixels to the screen as they arrive, without holding the whole picture. If the CRC is wrong at the end, it doesn't refresh.
- The frame saves the last picture drawn and its CRC. A restart then doesn't cause a redraw, and the photo can come back after a setup or pairing screen.

## What appears in Home Assistant

The integration creates one device with these entities:

| Entity | Type | What it does |
| --- | --- | --- |
| Current photo | `image` | Shows the photo now on the frame, as a JPEG |
| Next photo | `button` | Changes the photo now |
| Source | `select` | Surprise me, Family photos, or Wikipedia |
| Status | `sensor` | Ready, Updating, or Problem |
| Photo info | `sensor` | Title, author and licence |
| Last changed | `sensor` | When the photo last changed |

- The recipient's dashboard shows only the current photo, Next photo and Source.
- Saturation and 180-degree rotation are settings in the integration.
- A Home Assistant automation presses Next photo at the chosen times. The integration has no schedule of its own.
- The `epaper_frame.show_photo` action shows a named file from the `frame` folder, such as `special/rain.jpg`. Automations can use it, for example when it rains. It adds no entity, and refuses names that lead outside the folder.
- Photos in subfolders of `frame` never join the normal rotation. They appear only through that action, and stay until the next change.
- If the frame doesn't answer, its entities show as unavailable.
- Show the owner any other Home Assistant change before applying it.

## Choosing and preparing a photo, in the integration

**Choosing**

- A new family photo is shown at the next change, then joins the random pool.
- No photo repeats until the whole pool has been shown. Remember this across restarts.
- "Surprise me" picks at random from all sources.
- If a source fails, use a photo saved earlier. If nothing is available, leave the current photo up.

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

Each source is a separate Python module with the same interface, so adding or removing one leaves the rest alone.

**Family photos.** The owner uploads to a `frame` folder in Home Assistant's Media section. The integration reads that folder directly and never changes it.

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

- [x] On a computer, the Python code turns a photo into the 192,008-byte picture file and a PNG preview
- [x] On the Pi, a command reads the EEPROM and prints the panel type
- [x] A test pattern shows all six colours correctly
- [x] The Pi draws picture files made from a horizontal and a vertical photo, the right way up

### Phase 2: discovery, pairing and control

Test the integration on a separate Home Assistant first. Ask the owner before installing it on the real one.

- [x] An unpaired frame shows a code and appears as discovered without typing an address
- [x] Typing the address by hand also works
- [x] A wrong code or a swapped certificate is refused, and five failures produce a new code
- [x] Connections with no certificate or the wrong one are refused, and Home Assistant refuses a fake frame
- [ ] Next photo works from a phone, and Current photo matches the frame
- [ ] An automation changes the photo at the chosen times
- [ ] An automation can show a named photo from a subfolder
- [ ] Everything recovers after restarting the Pi or Home Assistant, and after the frame's address changes
- [x] Restarting the Pi doesn't redraw a picture already on the screen
- [x] Removing the frame from Home Assistant brings back a code
- [x] The fifth quick start opens pairing mode, and an unused one restores the old pairing and photo

### Phase 3: photo sources and daily use

- [ ] A new family photo appears at the next change
- [ ] Wikipedia works, including a day with no usable picture
- [ ] With the internet off, saved photos still rotate
- [ ] Home Assistant stays responsive while a large photo is processed
- [ ] The frame runs for a week with nobody touching it
- [ ] With the home Wi-Fi renamed, a phone can connect the frame to the new one, and it is still paired
- [ ] A wrong new password doesn't erase the old Wi-Fi
- [ ] After a power cut with a slow router, the frame returns to the old Wi-Fi and photo by itself
- [ ] Turning the router off while the frame is running doesn't change the screen

### Phase 4: simplify what's inside the frame

Choose one. Both answer the same requests, so the integration doesn't change.

|  | Minimal Linux on the Pi | ESP32 instead of the Pi |
| --- | --- | --- |
| New hardware | None | An ESP32 board, wired to the screen's 40-pin connector |
| System to maintain | A custom Linux image | No Linux |
| New code | Image, updates and Wi-Fi setup | Wi-Fi, web server, mDNS and pins; the driver is reused |

**If minimal Linux:** use Buildroot, starting from [raspberrypizero2w\_64\_defconfig](https://github.com/buildroot/buildroot/blob/master/configs/raspberrypizero2w_64_defconfig), with a read-only system. Keep settings on a small separate partition. For updates, keep two copies of the system and switch with `tryboot`, which [Raspberry Pi says](https://github.com/raspberrypi/documentation/blob/master/documentation/asciidoc/computers/raspberry-pi/bootflow-eeprom.adoc) all models support. Prove that on this board first, because it hasn't been tested with Buildroot.

**If ESP32:** receive the picture in small pieces and pass them straight to the screen. Espressif's HTTPS server can require one specific client certificate, but TLS uses extra memory. None of this has been tested with this screen, so start with a test pattern and one secure transfer on a loose board.

Checks for either one:

- [ ] Pulling the power 20 times, including during a refresh, never stops it starting, and any pairing mode it triggers returns to the old pairing
- [ ] A deliberately broken update returns to the previous version by itself
- [ ] All the pairing, Wi-Fi setup and recovery checks from phases 2 and 3 pass again

## Rules for the code

- Use one repository: the integration in `custom_components/epaper_frame/`, which is where HACS expects it, and the Rust program in `frame/`.
- Until the repository is public, install the integration by copying its folder by hand.
- Convert photos with Pillow, which Home Assistant already includes and Pimoroni's driver also uses.
- Run photo processing in a background thread, one photo at a time, and reject images above 50 megapixels.
- The frame program must not depend on any image library.
- Test the picture format from both sides with the same example files. Everything except the driver must be testable on a computer.
- Include a simulated frame, so the integration can be tested without the real screen.
- Keep passwords, keys, personal photos, names and home network details out of Git and logs from the first commit, because the repository may become public. Use made-up examples and freely licensed test photos.
- Write saved state to a temporary file and rename it, so a power cut can't leave it half written.
- Proposed licence: MIT, the same as Pimoroni's driver. Keep Pimoroni's copyright notice with the ported code.
