#!/usr/bin/env python3
"""Turn a photo into a picture file for the frame, plus a PNG preview."""

import argparse
import sys
from pathlib import Path

# Imported directly, so that this works without Home Assistant installed. Added
# last, so that the integration's files can't hide Python's own modules.
sys.path.append(
    str(Path(__file__).resolve().parent.parent / "custom_components/epaper_frame")
)
from picture import PhotoError, convert  # noqa: E402


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("photo", type=Path)
    parser.add_argument(
        "-o", "--output", type=Path, help="picture file to write (default: <photo>.epf)"
    )
    parser.add_argument(
        "-p",
        "--preview",
        type=Path,
        help="preview to write (default: <photo>.preview.png)",
    )
    parser.add_argument(
        "-s", "--saturation", type=float, default=0.5, help="0 to 1 (default: 0.5)"
    )
    parser.add_argument(
        "--rotate-180", action="store_true", help="for a panel mounted upside down"
    )
    args = parser.parse_args()

    output = args.output or args.photo.with_suffix(".epf")
    preview = args.preview or args.photo.with_suffix(".preview.png")
    if len({args.photo.resolve(), output.resolve(), preview.resolve()}) < 3:
        parser.error("the photo, picture file and preview must be different files")

    try:
        with args.photo.open("rb") as photo:
            picture = convert(
                photo, saturation=args.saturation, rotate_180=args.rotate_180
            )
        output.write_bytes(picture.data)
        picture.preview.save(preview, "PNG")
    except (OSError, PhotoError, ValueError) as err:
        sys.exit(f"{parser.prog}: {err}")
    print(f"Wrote {output} and {preview}")


if __name__ == "__main__":
    main()
