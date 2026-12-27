//! Conversion tests. All photos are generated here.

use std::io::Cursor;

use frame_core::convert::{ConvertError, Options, Picture, convert};
use frame_core::{HEIGHT, WIDTH, decode};
use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, ImageEncoder, ImageFormat, Rgb, RgbImage, Rgba, RgbaImage};

const BLACK: u8 = 0;
const WHITE: u8 = 1;
const RED: u8 = 3;
const BLUE: u8 = 5;

// The colours used at saturation 0.5, so that they convert without dithering.
const PALETTE_RED: Rgb<u8> = Rgb([205, 36, 37]);
const PALETTE_BLUE: Rgb<u8> = Rgb([30, 29, 174]);

fn png(image: impl Into<DynamicImage>) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    image.into().write_to(&mut out, ImageFormat::Png).unwrap();
    out.into_inner()
}

fn run(photo: &[u8], options: Options) -> Picture {
    convert(Cursor::new(photo), options).unwrap()
}

fn code(picture: &Picture, x: usize, y: usize) -> u8 {
    code_at(decode(&picture.message).unwrap(), x, y)
}

fn code_at(pixels: &[u8], x: usize, y: usize) -> u8 {
    let byte = pixels[(y * WIDTH + x) / 2];
    if x.is_multiple_of(2) {
        byte >> 4
    } else {
        byte & 0x0F
    }
}

/// Red on the top half and blue on the bottom half.
fn red_over_blue(width: u32, height: u32) -> RgbImage {
    RgbImage::from_fn(width, height, |_, y| {
        if y < height / 2 {
            PALETTE_RED
        } else {
            PALETTE_BLUE
        }
    })
}

#[test]
fn horizontal_photo_is_cropped_to_fill() {
    // A 2000x480 photo keeps only its middle 800 columns.
    let photo = RgbImage::from_fn(2000, 480, |x, _| {
        if (600..1400).contains(&x) {
            PALETTE_RED
        } else {
            PALETTE_BLUE
        }
    });
    let picture = run(&png(photo), Options::default());
    for (x, y) in [(0, 0), (799, 0), (0, 479), (799, 479), (400, 240)] {
        assert_eq!(code(&picture, x, y), RED, "at {x},{y}");
    }
}

#[test]
fn vertical_photo_is_whole_with_white_sides() {
    // Black, which would bleed into the sides if they were dithered.
    let picture = run(&png(RgbImage::new(480, 960)), Options::default());
    let pixels = decode(&picture.message).unwrap();
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let expected = if (280..520).contains(&x) {
                BLACK
            } else {
                WHITE
            };
            assert_eq!(code_at(pixels, x, y), expected, "at {x},{y}");
        }
    }
}

#[test]
fn square_photo_is_whole() {
    let picture = run(&png(RgbImage::new(100, 100)), Options::default());
    assert_eq!(code(&picture, 159, 240), WHITE);
    assert_eq!(code(&picture, 160, 0), BLACK);
    assert_eq!(code(&picture, 639, 479), BLACK);
    assert_eq!(code(&picture, 640, 240), WHITE);
}

#[test]
fn exif_rotation_comes_first() {
    // Stored horizontally with "rotate 90 clockwise to view", as phones do.
    let exif = b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
    let mut photo = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(&mut photo, 100);
    encoder.set_exif_metadata(exif.to_vec()).unwrap();
    encoder.encode_image(&red_over_blue(960, 480)).unwrap();

    let picture = run(&photo, Options::default());
    assert_eq!(code(&picture, 100, 240), WHITE, "should be vertical");
    // The stored top edge ends up on the right.
    assert_eq!(code(&picture, 300, 240), BLUE);
    assert_eq!(code(&picture, 500, 240), RED);
}

#[test]
fn rotate_180_turns_the_message_but_not_the_preview() {
    let photo = png(red_over_blue(800, 480));
    let normal = run(&photo, Options::default());
    let turned = run(
        &photo,
        Options {
            rotate_180: true,
            ..Options::default()
        },
    );
    assert_eq!(code(&normal, 0, 0), RED);
    assert_eq!(code(&turned, 0, 0), BLUE);
    assert_eq!(code(&turned, 799, 479), RED);
    assert_eq!(normal.preview, turned.preview);
}

#[test]
fn transparent_parts_become_white() {
    let photo = RgbaImage::from_pixel(800, 480, Rgba([0, 0, 0, 0]));
    let picture = run(&png(photo), Options::default());
    assert_eq!(code(&picture, 400, 240), WHITE);
}

#[test]
fn dithering_keeps_average_brightness() {
    let photo = RgbImage::from_pixel(800, 480, Rgb([110, 110, 110]));
    let picture = run(&png(photo), Options::default());
    for c in 0..3 {
        let sum: u64 = picture.preview.pixels().map(|p| u64::from(p.0[c])).sum();
        let average = sum as f64 / (WIDTH * HEIGHT) as f64;
        assert!(
            (average - 110.0).abs() < 1.0,
            "channel {c} averages {average}"
        );
    }
}

#[test]
fn extreme_shapes_do_not_fail() {
    for (w, h) in [(1, 1), (5000, 1), (1, 5000), (801, 480), (3, 2)] {
        run(&png(RgbImage::new(w, h)), Options::default());
    }
}

#[test]
fn refuses_bad_input() {
    let options = Options::default();
    assert!(matches!(
        convert(Cursor::new(b"not a photo"), options),
        Err(ConvertError::Image(_))
    ));
    let whole = png(red_over_blue(800, 480));
    assert!(convert(Cursor::new(&whole[..whole.len() / 2]), options).is_err());

    // Changes only the PNG's stated size: 10,000 x 5,001 is just over the limit.
    let mut huge = png(RgbImage::new(1, 1));
    huge[16..20].copy_from_slice(&10_000u32.to_be_bytes());
    huge[20..24].copy_from_slice(&5_001u32.to_be_bytes());
    let crc = crc32fast::hash(&huge[12..29]);
    huge[29..33].copy_from_slice(&crc.to_be_bytes());
    assert!(matches!(
        convert(Cursor::new(&huge), options),
        Err(ConvertError::TooLarge { .. })
    ));

    for saturation in [-0.1, 1.1, f32::NAN] {
        let options = Options {
            saturation,
            ..options
        };
        assert!(matches!(
            convert(Cursor::new(&whole), options),
            Err(ConvertError::Saturation)
        ));
    }
}
