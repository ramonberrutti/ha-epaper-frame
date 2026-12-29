//! The picture format that Home Assistant sends to the frame.
//!
//! | Bytes        | Content                                              |
//! | ------------ | ---------------------------------------------------- |
//! | 0 to 3       | `EPF1`                                               |
//! | 4 to 7       | CRC-32 (IEEE, as in zlib) of the pixels, little-endian |
//! | 8 to 192,007 | Pixels, two per byte, left pixel in the high four bits |

use std::fmt;

pub const WIDTH: usize = 800;
pub const HEIGHT: usize = 480;
pub const PIXEL_COUNT: usize = WIDTH * HEIGHT;
pub const PIXEL_BYTES: usize = PIXEL_COUNT / 2;
pub const HEADER_BYTES: usize = 8;
pub const FILE_BYTES: usize = HEADER_BYTES + PIXEL_BYTES;
pub const MAGIC: [u8; 4] = *b"EPF1";

/// The screen's own colour codes. Code 4 is not used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Colour {
    Black = 0,
    White = 1,
    Yellow = 2,
    Red = 3,
    Blue = 5,
    Green = 6,
}

impl Colour {
    pub const ALL: [Colour; 6] = [
        Colour::Black,
        Colour::White,
        Colour::Yellow,
        Colour::Red,
        Colour::Blue,
        Colour::Green,
    ];
}

#[derive(Debug, PartialEq, Eq)]
pub enum FormatError {
    Length(usize),
    Magic,
    Crc { expected: u32, actual: u32 },
    ColourCode(u8),
}

impl fmt::Display for FormatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Length(n) => write!(f, "picture is {n} bytes, expected {FILE_BYTES}"),
            Self::Magic => write!(f, "not an EPF1 picture"),
            Self::Crc { expected, actual } => write!(
                f,
                "picture is damaged: CRC is {actual:08x}, expected {expected:08x}"
            ),
            Self::ColourCode(c) => write!(f, "picture contains unknown colour code {c}"),
        }
    }
}

impl std::error::Error for FormatError {}

/// Builds a complete picture file from one colour per pixel.
///
/// # Panics
/// If there are not exactly [`PIXEL_COUNT`] colours.
pub fn encode(colours: &[Colour]) -> Vec<u8> {
    assert_eq!(colours.len(), PIXEL_COUNT, "wrong number of pixels");
    let mut file = Vec::with_capacity(FILE_BYTES);
    file.extend_from_slice(&MAGIC);
    file.extend_from_slice(&[0; 4]);
    file.extend(
        colours
            .chunks_exact(2)
            .map(|pair| (pair[0] as u8) << 4 | pair[1] as u8),
    );
    let crc = crc32fast::hash(&file[HEADER_BYTES..]);
    file[4..HEADER_BYTES].copy_from_slice(&crc.to_le_bytes());
    file
}

/// The CRC stored in a file that [`encode`] made or [`decode`] accepted.
pub fn stored_crc(file: &[u8]) -> u32 {
    u32::from_le_bytes([file[4], file[5], file[6], file[7]])
}

/// Checks a complete picture file and returns its packed pixels.
pub fn decode(file: &[u8]) -> Result<&[u8], FormatError> {
    if file.len() != FILE_BYTES {
        return Err(FormatError::Length(file.len()));
    }
    let (header, pixels) = file.split_at(HEADER_BYTES);
    if header[..4] != MAGIC {
        return Err(FormatError::Magic);
    }
    let expected = stored_crc(header);
    let actual = crc32fast::hash(pixels);
    if expected != actual {
        return Err(FormatError::Crc { expected, actual });
    }
    for code in pixels.iter().flat_map(|b| [b >> 4, b & 0x0F]) {
        if !Colour::ALL.iter().any(|&c| c as u8 == code) {
            return Err(FormatError::ColourCode(code));
        }
    }
    Ok(pixels)
}

/// Six vertical bars, left to right: black, white, yellow, red, blue, green.
/// A black arrow on the white bar points to the top of the picture.
pub fn test_pattern() -> Vec<Colour> {
    let mut colours = Vec::with_capacity(PIXEL_COUNT);
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let bar = Colour::ALL[x * Colour::ALL.len() / WIDTH];
            colours.push(if in_arrow(x, y) { Colour::Black } else { bar });
        }
    }
    colours
}

fn in_arrow(x: usize, y: usize) -> bool {
    let from_centre = x.abs_diff(WIDTH / 4); // the middle of the second bar
    match y {
        40..90 => from_centre <= y - 40,
        90..170 => from_centre <= 15,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_layout() {
        let mut colours = vec![Colour::White; PIXEL_COUNT];
        colours[0] = Colour::Green;
        colours[1] = Colour::Red;
        colours[PIXEL_COUNT - 1] = Colour::Blue;
        let file = encode(&colours);
        assert_eq!(file.len(), 192_008);
        assert_eq!(&file[..4], b"EPF1");
        assert_eq!(file[8], 0x63);
        assert_eq!(file[9], 0x11);
        assert_eq!(file[192_007], 0x15);
        assert_eq!(decode(&file).unwrap(), &file[8..]);
    }

    #[test]
    fn crc_is_ieee_little_endian() {
        // Python: zlib.crc32(b"\x11" * 192000)
        let file = encode(&vec![Colour::White; PIXEL_COUNT]);
        assert_eq!(file[4..8], WHITE_CRC.to_le_bytes());
    }
    const WHITE_CRC: u32 = 0xa16336d0;

    #[test]
    fn rejects_bad_files() {
        let good = encode(&test_pattern());
        assert_eq!(decode(&good[1..]), Err(FormatError::Length(192_007)));

        let mut bad = good.clone();
        bad[3] = b'2';
        assert_eq!(decode(&bad), Err(FormatError::Magic));

        let mut bad = good.clone();
        bad[100_000] ^= 0x10;
        assert!(matches!(decode(&bad), Err(FormatError::Crc { .. })));

        let mut bad = good;
        bad[8] = 0x40;
        let crc = crc32fast::hash(&bad[8..]);
        bad[4..8].copy_from_slice(&crc.to_le_bytes());
        assert_eq!(decode(&bad), Err(FormatError::ColourCode(4)));
    }

    #[test]
    fn matches_the_shared_example() {
        // The Python tests check their encoder against the same file.
        let example = include_bytes!("../../tests/examples/test-pattern.epf");
        assert!(encode(&test_pattern()) == example, "files differ");
        assert!(decode(example).is_ok());
    }

    #[test]
    fn test_pattern_bars() {
        let p = test_pattern();
        let last_row = &p[PIXEL_COUNT - WIDTH..];
        let centres: Vec<_> = (0..6).map(|i| last_row[(2 * i + 1) * WIDTH / 12]).collect();
        assert_eq!(centres, Colour::ALL);
        assert_eq!(p[100 * WIDTH + 200], Colour::Black);
    }
}
