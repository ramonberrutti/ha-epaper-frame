"""Conversion tests. All photos are generated here."""

import io
import random
import subprocess
import sys
from pathlib import Path
from zlib import crc32

import pytest
from PIL import Image, ImageDraw, ImageStat

from custom_components.epaper_frame.picture import (
    HEIGHT,
    MEASURED,
    PURE,
    WIDTH,
    PhotoError,
    Picture,
    _palette,
    convert,
    encode,
)

ROOT = Path(__file__).parent.parent
EXAMPLES = ROOT / "tests/examples"

BLACK, WHITE, RED, BLUE = 0, 1, 3, 5
# The colours used at saturation 0.5, so that they convert without dithering.
PALETTE_RED = (205, 36, 37)
PALETTE_BLUE = (30, 29, 174)


def file(image: Image.Image, format: str = "PNG", **options) -> io.BytesIO:
    out = io.BytesIO()
    image.save(out, format, **options)
    out.seek(0)
    return out


def code(picture: Picture, x: int, y: int) -> int:
    byte = picture.data[8 + (y * WIDTH + x) // 2]
    return byte & 0x0F if x % 2 else byte >> 4


def red_over_blue(width: int, height: int) -> Image.Image:
    image = Image.new("RGB", (width, height), PALETTE_BLUE)
    image.paste(PALETTE_RED, (0, 0, width, height // 2))
    return image


def test_encoder_matches_the_shared_example():
    """The Rust tests check their test pattern against the same file."""
    pattern = Image.new("L", (WIDTH, HEIGHT))
    pattern.putdata([x * 6 // WIDTH for x in range(WIDTH)] * HEIGHT)
    draw = ImageDraw.Draw(pattern)
    for y in range(40, 90):
        draw.line((200 - (y - 40), y, 200 + (y - 40), y), fill=0)
    draw.rectangle((185, 90, 215, 169), fill=0)
    example = (EXAMPLES / "test-pattern.epf").read_bytes()
    assert encode(pattern.tobytes()) == example


def test_file_layout():
    image = Image.effect_noise((900, 700), 90).convert("RGB")
    data = convert(file(image)).data
    assert len(data) == 192_008
    assert data[:4] == b"EPF1"
    assert int.from_bytes(data[4:8], "little") == crc32(data[8:])
    assert {n for byte in data[8:] for n in (byte >> 4, byte & 15)} <= {
        0,
        1,
        2,
        3,
        5,
        6,
    }


def test_palette_matches_pimoroni():
    assert _palette(0) == list(PURE)
    assert _palette(1) == list(MEASURED)
    # Pimoroni's _palette_blend(0.5)
    assert _palette(0.5) == [
        *(0, 0, 0), *(208, 209, 210), *(231, 222, 35),
        *(205, 36, 37), *(30, 29, 174), *(29, 173, 35),
    ]  # fmt: skip


def test_horizontal_photo_is_cropped_to_fill():
    # A 2000x480 photo keeps only its middle 800 columns.
    image = Image.new("RGB", (2000, 480), PALETTE_BLUE)
    image.paste(PALETTE_RED, (600, 0, 1400, 480))
    picture = convert(file(image))
    for x, y in [(0, 0), (799, 0), (0, 479), (799, 479), (400, 240)]:
        assert code(picture, x, y) == RED


def test_vertical_photo_is_whole_with_white_sides():
    # Black, which would bleed into the sides if they were dithered.
    picture = convert(file(Image.new("RGB", (480, 960))))
    for y in range(HEIGHT):
        for x in range(WIDTH):
            assert code(picture, x, y) == (BLACK if 280 <= x < 520 else WHITE)


def test_square_photo_is_whole():
    picture = convert(file(Image.new("RGB", (100, 100))))
    assert [code(picture, x, 240) for x in (159, 160, 639, 640)] == [
        WHITE, BLACK, BLACK, WHITE,
    ]  # fmt: skip


@pytest.mark.parametrize("scale", [1, 8])  # 8 also loads at a reduced size
def test_exif_rotation_comes_first(scale):
    # Stored horizontally with "rotate 90 clockwise to view", as phones do.
    exif = Image.Exif()
    exif[0x0112] = 6
    photo = file(red_over_blue(960 * scale, 480 * scale), "JPEG", quality=95, exif=exif)
    picture = convert(photo)
    assert code(picture, 100, 240) == WHITE, "should be vertical"
    # The stored top edge ends up on the right.
    assert code(picture, 300, 240) == BLUE
    assert code(picture, 500, 240) == RED


def test_damaged_exif_is_ignored():
    photo = file(red_over_blue(800, 480), "JPEG", exif=b"Exif\0\0MM\0*\xff\xff\xff\xff")
    assert code(convert(photo), 400, 10) == RED


def test_rotate_180_turns_the_picture_but_not_the_preview():
    normal = convert(file(red_over_blue(800, 480)))
    turned = convert(file(red_over_blue(800, 480)), rotate_180=True)
    assert code(normal, 0, 0) == RED
    assert code(turned, 0, 0) == BLUE
    assert code(turned, 799, 479) == RED
    assert normal.preview.tobytes() == turned.preview.tobytes()


@pytest.mark.parametrize("mode", ["RGBA", "LA"])
def test_transparent_parts_become_white(mode):
    picture = convert(file(Image.new(mode, (800, 480), 0)))
    assert code(picture, 400, 240) == WHITE


def test_dithering_keeps_average_brightness():
    picture = convert(file(Image.new("RGB", (800, 480), (110, 110, 110))))
    for average in ImageStat.Stat(picture.preview.convert("RGB")).mean:
        assert average == pytest.approx(110, abs=2)


def test_16_bit_grey_keeps_its_brightness():
    picture = convert(file(Image.new("I;16", (800, 480), 110 * 257)))
    assert ImageStat.Stat(picture.preview.convert("L")).mean[0] == pytest.approx(
        110, abs=2
    )


@pytest.mark.parametrize(
    ("mode", "format"),
    [("CMYK", "JPEG"), ("L", "JPEG"), ("P", "PNG"), ("1", "PNG"), ("RGB", "WEBP")],
)
def test_other_kinds_of_photo(mode, format):
    assert len(convert(file(Image.new(mode, (900, 600)), format)).data) == 192_008


@pytest.mark.parametrize("size", [(1, 1), (5000, 1), (1, 5000), (801, 480), (3, 2)])
def test_extreme_shapes_do_not_fail(size):
    assert len(convert(file(Image.new("RGB", size))).data) == 192_008


def test_refuses_bad_photos():
    with pytest.raises(PhotoError, match="not a JPEG"):
        convert(io.BytesIO(b"not a photo"))
    with pytest.raises(PhotoError, match="not a JPEG"):
        convert(file(red_over_blue(800, 480), "GIF"))
    for format in ("JPEG", "PNG", "WEBP"):
        noise = Image.frombytes("RGB", (300, 300), random.Random(1).randbytes(270_000))
        whole = file(noise, format).getvalue()
        with pytest.raises(PhotoError):
            convert(io.BytesIO(whole[: len(whole) // 2]))


@pytest.mark.parametrize("size", [(10_000, 5_001), (60_000, 60_000)])
def test_refuses_huge_photos_before_loading_them(size):
    # Changes only the size that the PNG states.
    photo = bytearray(file(Image.new("RGB", (1, 1))).getvalue())
    photo[16:24] = size[0].to_bytes(4) + size[1].to_bytes(4)
    photo[29:33] = crc32(photo[12:29]).to_bytes(4)
    with pytest.raises(PhotoError, match="50 megapixel"):
        convert(io.BytesIO(photo))


@pytest.mark.parametrize("saturation", [-0.1, 1.1, float("nan")])
def test_refuses_bad_saturation(saturation):
    with pytest.raises(ValueError, match="saturation"):
        convert(file(red_over_blue(800, 480)), saturation=saturation)


def test_command(tmp_path):
    photo = tmp_path / "photo.jpg"
    red_over_blue(800, 480).save(photo)
    command = [sys.executable, ROOT / "scripts/convert.py", photo]
    subprocess.run(command, check=True)
    assert (tmp_path / "photo.epf").stat().st_size == 192_008
    assert Image.open(tmp_path / "photo.preview.png").size == (WIDTH, HEIGHT)

    before = photo.read_bytes()
    result = subprocess.run([*command, "-o", photo], capture_output=True, text=True)
    assert result.returncode != 0
    assert "different files" in result.stderr
    assert photo.read_bytes() == before
