//! Turns a photo into the frame's six colours.

use std::fmt;
use std::io::{BufRead, Seek};

use image::imageops::FilterType;
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageError, ImageReader, Rgb, RgbImage};

use crate::{Colour, HEIGHT, PIXEL_COUNT, WIDTH, encode};

pub const MAX_PIXELS: u64 = 50_000_000;

/// Pimoroni's two palettes, in the order of [`Colour::ALL`]: pure colours, and
/// colours close to what the screen really shows. Saturation blends them.
const PURE: [[u8; 3]; 6] = [
    [0, 0, 0],
    [255, 255, 255],
    [255, 255, 0],
    [255, 0, 0],
    [0, 0, 255],
    [0, 255, 0],
];
const MEASURED: [[u8; 3]; 6] = [
    [0, 0, 0],
    [161, 164, 165],
    [208, 190, 71],
    [156, 72, 75],
    [61, 59, 94],
    [58, 91, 70],
];

#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// 0.0 to 1.0. Higher gives stronger colours.
    pub saturation: f32,
    /// For a panel mounted upside down.
    pub rotate_180: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            saturation: 0.5,
            rotate_180: false,
        }
    }
}

#[derive(Debug)]
pub enum ConvertError {
    TooLarge { width: u32, height: u32 },
    Saturation,
    Image(ImageError),
}

impl fmt::Display for ConvertError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge { width, height } => {
                write!(f, "photo is {width}x{height}, above the 50 megapixel limit")
            }
            Self::Saturation => write!(f, "saturation must be between 0 and 1"),
            Self::Image(e) => write!(f, "cannot read photo: {e}"),
        }
    }
}

impl std::error::Error for ConvertError {}

impl From<ImageError> for ConvertError {
    fn from(e: ImageError) -> Self {
        Self::Image(e)
    }
}

pub struct Picture {
    /// The complete message for the frame.
    pub message: Vec<u8>,
    /// The picture in the screen's colours, as a viewer sees it, so always upright.
    pub preview: RgbImage,
    /// The same picture before it was reduced to six colours.
    pub photo: RgbImage,
}

/// Converts a JPEG, PNG or WebP photo.
pub fn convert(photo: impl BufRead + Seek, options: Options) -> Result<Picture, ConvertError> {
    if !(0.0..=1.0).contains(&options.saturation) {
        return Err(ConvertError::Saturation);
    }
    let palette = palette(options.saturation);
    let image = load(photo)?;
    let mut colours = dither(&image, &palette);

    let preview = RgbImage::from_fn(WIDTH as u32, HEIGHT as u32, |x, y| {
        Rgb(palette[index(colours[y as usize * WIDTH + x as usize])])
    });
    if options.rotate_180 {
        colours.reverse();
    }
    let mut photo = RgbImage::from_pixel(WIDTH as u32, HEIGHT as u32, Rgb([255; 3]));
    let left = (photo.width() - image.width()) / 2;
    image::imageops::replace(&mut photo, &image, left.into(), 0);
    Ok(Picture {
        message: encode(&colours),
        preview,
        photo,
    })
}

/// A photo scaled for the screen. Vertical photos are narrower than the screen.
fn load(photo: impl BufRead + Seek) -> Result<RgbImage, ConvertError> {
    let reader = ImageReader::new(photo)
        .with_guessed_format()
        .map_err(ImageError::IoError)?;
    let mut decoder = reader.into_decoder()?;
    let (width, height) = decoder.dimensions();
    if u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(ConvertError::TooLarge { width, height });
    }
    // Unreadable rotation data is no reason to refuse the photo.
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut image = DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    Ok(on_white(&scale(&image)))
}

/// Crops horizontal photos to fill the screen and keeps the others whole.
fn scale(image: &DynamicImage) -> DynamicImage {
    let (w, h) = (u64::from(image.width()), u64::from(image.height()));
    let (sw, sh) = (WIDTH as u64, HEIGHT as u64);
    if h >= w {
        let width = (w * sh / h).max(1) as u32;
        return image.resize_exact(width, sh as u32, FilterType::Lanczos3);
    }
    let (cw, ch) = if w * sh > h * sw {
        ((h * sw / sh).max(1), h)
    } else {
        (w, (w * sh / sw).max(1))
    };
    image
        .crop_imm(
            ((w - cw) / 2) as u32,
            ((h - ch) / 2) as u32,
            cw as u32,
            ch as u32,
        )
        .resize_exact(sw as u32, sh as u32, FilterType::Lanczos3)
}

/// Transparent parts of a photo become white.
fn on_white(image: &DynamicImage) -> RgbImage {
    if !image.color().has_alpha() {
        return image.to_rgb8();
    }
    let rgba = image.to_rgba8();
    RgbImage::from_fn(rgba.width(), rgba.height(), |x, y| {
        let [r, g, b, a] = rgba.get_pixel(x, y).0;
        let blend =
            |c: u8| ((u32::from(c) * u32::from(a) + 255 * (255 - u32::from(a))) / 255) as u8;
        Rgb([blend(r), blend(g), blend(b)])
    })
}

fn palette(saturation: f32) -> [[u8; 3]; 6] {
    std::array::from_fn(|i| {
        std::array::from_fn(|c| {
            let measured = f32::from(MEASURED[i][c]) * saturation;
            let pure = f32::from(PURE[i][c]) * (1.0 - saturation);
            (measured + pure) as u8
        })
    })
}

fn index(colour: Colour) -> usize {
    Colour::ALL.iter().position(|&c| c == colour).unwrap()
}

/// Floyd-Steinberg dithering, centred on the screen. The sides stay pure white
/// because they are never dithered.
fn dither(image: &RgbImage, palette: &[[u8; 3]; 6]) -> Vec<Colour> {
    let width = image.width() as usize;
    let left = (WIDTH - width) / 2;
    let mut out = vec![Colour::White; PIXEL_COUNT];
    // Error carried into each row, with one spare cell at each end.
    let mut current = vec![[0f32; 3]; width + 2];
    let mut next = current.clone();

    for y in 0..HEIGHT {
        for x in 0..width {
            let pixel = image.get_pixel(x as u32, y as u32).0;
            let wanted: [f32; 3] = std::array::from_fn(|c| {
                (f32::from(pixel[c]) + current[x + 1][c]).clamp(0.0, 255.0)
            });
            let best = nearest(wanted, palette);
            out[y * WIDTH + left + x] = Colour::ALL[best];
            for c in 0..3 {
                let error = wanted[c] - f32::from(palette[best][c]);
                current[x + 2][c] += error * 7.0 / 16.0;
                next[x][c] += error * 3.0 / 16.0;
                next[x + 1][c] += error * 5.0 / 16.0;
                next[x + 2][c] += error * 1.0 / 16.0;
            }
        }
        std::mem::swap(&mut current, &mut next);
        next.fill([0.0; 3]);
    }
    out
}

fn nearest(wanted: [f32; 3], palette: &[[u8; 3]; 6]) -> usize {
    let distance =
        |p: &[u8; 3]| -> f32 { (0..3).map(|c| (wanted[c] - f32::from(p[c])).powi(2)).sum() };
    (0..palette.len())
        .min_by(|&a, &b| distance(&palette[a]).total_cmp(&distance(&palette[b])))
        .unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_matches_pimoroni() {
        assert_eq!(palette(0.0), PURE);
        assert_eq!(palette(1.0), MEASURED);
        // Pimoroni's _palette_blend(0.5)
        assert_eq!(
            palette(0.5),
            [
                [0, 0, 0],
                [208, 209, 210],
                [231, 222, 35],
                [205, 36, 37],
                [30, 29, 174],
                [29, 173, 35]
            ]
        );
    }
}
