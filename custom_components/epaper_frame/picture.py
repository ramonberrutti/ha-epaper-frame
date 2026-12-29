"""Turns a photo into a picture for the frame.

The palettes come from Pimoroni's inky_e673.py. MIT licence, Copyright (c) 2018
Pimoroni Ltd. See LICENSE-PIMORONI.
"""

from dataclasses import dataclass
from typing import BinaryIO
from zlib import crc32

from PIL import Image, ImageOps

WIDTH, HEIGHT = 800, 480
MAX_PIXELS = 50_000_000
FORMATS = ("JPEG", "PNG", "WEBP")

# The screen's codes for black, white, yellow, red, blue and green. Code 4 is
# not used. The palettes below are in the same order.
CODES = bytes((0, 1, 2, 3, 5, 6))
WHITE = 1

# Pure colours, and colours close to what the screen really shows. Saturation
# blends the two.
PURE = (0, 0, 0, 255, 255, 255, 255, 255, 0, 255, 0, 0, 0, 0, 255, 0, 255, 0)
MEASURED = (0, 0, 0, 161, 164, 165, 208, 190, 71, 156, 72, 75, 61, 59, 94, 58, 91, 70)


class PhotoError(Exception):
    """The photo can't be used."""


@dataclass(frozen=True, slots=True)
class Picture:
    """A photo, ready for the frame."""

    data: bytes
    """The complete picture file."""
    preview: Image.Image
    """The picture in the screen's colours, always upright."""
    photo: Image.Image
    """The same picture before it was reduced to six colours."""


def convert(
    photo: BinaryIO, *, saturation: float = 0.5, rotate_180: bool = False
) -> Picture:
    """Convert a JPEG, PNG or WebP photo. Slow, so don't call it in an event loop."""
    if not 0 <= saturation <= 1:
        raise ValueError("saturation must be between 0 and 1")
    palette = _palette(saturation)
    colours = Image.new("P", (1, 1))
    colours.putpalette(palette)

    fitted = _fit(_load(photo))
    position = ((WIDTH - fitted.width) // 2, 0)
    whole = Image.new("RGB", (WIDTH, HEIGHT), "white")
    whole.paste(fitted, position)

    image = fitted.quantize(palette=colours, dither=Image.Dither.FLOYDSTEINBERG)
    # Added after dithering, so the sides of a vertical photo stay pure white.
    preview = Image.new("P", (WIDTH, HEIGHT), WHITE)
    preview.putpalette(palette)
    preview.paste(image, position)

    pixels = preview.tobytes()
    return Picture(encode(pixels[::-1] if rotate_180 else pixels), preview, whole)


def encode(pixels: bytes) -> bytes:
    """Build a picture file from one byte per pixel, each an index into CODES."""
    if len(pixels) != WIDTH * HEIGHT:
        raise ValueError("wrong number of pixels")
    packed = bytes(
        CODES[left] << 4 | CODES[right]
        for left, right in zip(pixels[::2], pixels[1::2], strict=True)
    )
    return b"EPF1" + crc32(packed).to_bytes(4, "little") + packed


def _palette(saturation: float) -> list[int]:
    return [
        int(measured * saturation + pure * (1 - saturation))
        for measured, pure in zip(MEASURED, PURE, strict=True)
    ]


def _load(photo: BinaryIO) -> Image.Image:
    """Read a photo, turn it upright and put it on white."""
    try:
        image = Image.open(photo, formats=FORMATS)
        if image.width * image.height > MAX_PIXELS:
            raise PhotoError(
                f"photo is {image.width}x{image.height}, above the 50 megapixel limit"
            )
        # Lets a large JPEG load at a reduced size, which saves time and memory.
        image.draft("RGB", (2 * WIDTH, 2 * WIDTH))
        image.load()
    except Image.UnidentifiedImageError as err:
        raise PhotoError("not a JPEG, PNG or WebP photo") from err
    except Image.DecompressionBombError as err:
        raise PhotoError("photo is above the 50 megapixel limit") from err
    except (OSError, SyntaxError, ValueError) as err:
        raise PhotoError(f"cannot read photo: {err}") from err

    try:
        image = ImageOps.exif_transpose(image)
    except Exception:  # noqa: BLE001
        pass  # Damaged rotation data is no reason to refuse the photo.

    if image.mode.startswith("I;16"):
        # Pillow would cut 16-bit greys off at 255 instead of scaling them.
        image = image.point(lambda value: value * (1 / 257)).convert("L")
    if image.has_transparency_data:
        image = image.convert("RGBA")
        return Image.alpha_composite(
            Image.new("RGBA", image.size, "white"), image
        ).convert("RGB")
    return image.convert("RGB")


def _fit(image: Image.Image) -> Image.Image:
    """Crop a horizontal photo to fill the screen, and keep any other whole."""
    if image.width > image.height:
        return ImageOps.fit(image, (WIDTH, HEIGHT), Image.Resampling.LANCZOS)
    width = max(1, image.width * HEIGHT // image.height)
    return image.resize((width, HEIGHT), Image.Resampling.LANCZOS)
