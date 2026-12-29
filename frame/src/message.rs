//! The pairing screen, drawn with letters stored as simple bitmaps.

use crate::picture::{Colour, HEIGHT, PIXEL_COUNT, WIDTH, encode};

const LETTER_WIDTH: usize = 5;
const LETTER_HEIGHT: usize = 7;

/// A picture file that shows the frame's name and pairing code.
pub fn pairing_code(name: &str, code: &str) -> Vec<u8> {
    let mut pixels = vec![Colour::White; PIXEL_COUNT];
    let (left, right) = code.split_at(code.len() / 2);
    write(&mut pixels, &name.to_uppercase(), 60, 5);
    write(&mut pixels, &format!("{left} {right}"), 184, 16);
    write(&mut pixels, "TYPE THIS CODE IN HOME ASSISTANT", 385, 4);
    encode(&pixels)
}

/// Writes one centred line. Each bitmap dot becomes a square of `scale` pixels.
fn write(pixels: &mut [Colour], text: &str, top: usize, scale: usize) {
    let step = (LETTER_WIDTH + 1) * scale;
    let width = (text.chars().count() * step).saturating_sub(scale);
    let left = WIDTH.saturating_sub(width) / 2;
    for (i, letter) in text.chars().enumerate() {
        let columns = bitmap(letter);
        for y in 0..LETTER_HEIGHT * scale {
            for x in 0..LETTER_WIDTH * scale {
                let (px, py) = (left + i * step + x, top + y);
                if columns[x / scale] >> (y / scale) & 1 == 1 && px < WIDTH && py < HEIGHT {
                    pixels[py * WIDTH + px] = Colour::Black;
                }
            }
        }
    }
}

/// Five columns, left to right, with the top dot in the lowest bit.
fn bitmap(letter: char) -> [u8; LETTER_WIDTH] {
    match letter {
        '0' => [0x3E, 0x51, 0x49, 0x45, 0x3E],
        '1' => [0x00, 0x42, 0x7F, 0x40, 0x00],
        '2' => [0x42, 0x61, 0x51, 0x49, 0x46],
        '3' => [0x21, 0x41, 0x45, 0x4B, 0x31],
        '4' => [0x18, 0x14, 0x12, 0x7F, 0x10],
        '5' => [0x27, 0x45, 0x45, 0x45, 0x39],
        '6' => [0x3C, 0x4A, 0x49, 0x49, 0x30],
        '7' => [0x01, 0x71, 0x09, 0x05, 0x03],
        '8' => [0x36, 0x49, 0x49, 0x49, 0x36],
        '9' => [0x06, 0x49, 0x49, 0x29, 0x1E],
        'A' => [0x7E, 0x11, 0x11, 0x11, 0x7E],
        'B' => [0x7F, 0x49, 0x49, 0x49, 0x36],
        'C' => [0x3E, 0x41, 0x41, 0x41, 0x22],
        'D' => [0x7F, 0x41, 0x41, 0x22, 0x1C],
        'E' => [0x7F, 0x49, 0x49, 0x49, 0x41],
        'F' => [0x7F, 0x09, 0x09, 0x09, 0x01],
        'G' => [0x3E, 0x41, 0x49, 0x49, 0x7A],
        'H' => [0x7F, 0x08, 0x08, 0x08, 0x7F],
        'I' => [0x00, 0x41, 0x7F, 0x41, 0x00],
        'J' => [0x20, 0x40, 0x41, 0x3F, 0x01],
        'K' => [0x7F, 0x08, 0x14, 0x22, 0x41],
        'L' => [0x7F, 0x40, 0x40, 0x40, 0x40],
        'M' => [0x7F, 0x02, 0x0C, 0x02, 0x7F],
        'N' => [0x7F, 0x04, 0x08, 0x10, 0x7F],
        'O' => [0x3E, 0x41, 0x41, 0x41, 0x3E],
        'P' => [0x7F, 0x09, 0x09, 0x09, 0x06],
        'Q' => [0x3E, 0x41, 0x51, 0x21, 0x5E],
        'R' => [0x7F, 0x09, 0x19, 0x29, 0x46],
        'S' => [0x46, 0x49, 0x49, 0x49, 0x31],
        'T' => [0x01, 0x01, 0x7F, 0x01, 0x01],
        'U' => [0x3F, 0x40, 0x40, 0x40, 0x3F],
        'V' => [0x1F, 0x20, 0x40, 0x20, 0x1F],
        'W' => [0x3F, 0x40, 0x38, 0x40, 0x3F],
        'X' => [0x63, 0x14, 0x08, 0x14, 0x63],
        'Y' => [0x07, 0x08, 0x70, 0x08, 0x07],
        'Z' => [0x61, 0x51, 0x49, 0x45, 0x43],
        '-' => [0x08; LETTER_WIDTH],
        _ => [0; LETTER_WIDTH],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::picture::decode;

    #[test]
    fn code_is_drawn_and_differs() {
        let first = pairing_code("Photo frame 1A2B", "012345");
        let second = pairing_code("Photo frame 1A2B", "012346");
        assert!(decode(&first).is_ok());
        assert!(first != second);
    }

    #[test]
    fn long_names_do_not_fail() {
        decode(&pairing_code(&"W".repeat(200), "012345")).unwrap();
    }
}
