//! Call instruction decoding for shadow-stack profiling.
use crate::elf::{CodeImage, Isa};

/// Returns the byte length of a call instruction present in the code image.
/// Calls into unmapped code (such as boot ROM) cannot be recognized.
pub fn call_len(isa: Isa, image: &CodeImage, pc: u32) -> Option<u32> {
    let w = image.read_u16(pc)?;
    match isa {
        Isa::Thumb => {
            if w & 0xf800 == 0xf000 && image.read_u16(pc.checked_add(2)?)? & 0xd000 == 0xd000 {
                Some(4)
            } else if w & 0xff87 == 0x4780 {
                Some(2)
            } else {
                None
            }
        }
        Isa::Avr => {
            if w & 0xfe0e == 0x940e && image.read_u16(pc.checked_add(2)?).is_some() {
                Some(4)
            } else if w & 0xf000 == 0xd000 || w == 0x9509 || w == 0x9519 {
                Some(2)
            } else {
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn thumb_encodings() {
        for (words, expected) in [
            ([0xf000, 0xf800], Some(4)),
            ([0x4780, 0], Some(2)),
            ([0x4700, 0], None),
            ([0xf000, 0xc800], None),
        ] {
            let image =
                CodeImage::from_bytes(0, words.into_iter().flat_map(u16::to_le_bytes).collect());
            assert_eq!(call_len(Isa::Thumb, &image, 0), expected);
        }
    }
    #[test]
    fn avr_encodings() {
        for (w, expected) in [
            (0x940e, Some(4)),
            (0xd000, Some(2)),
            (0x9509, Some(2)),
            (0x9519, Some(2)),
            (0x9508, None),
            (0x940c, None),
        ] {
            let image = CodeImage::from_bytes(0, [(w as u16).to_le_bytes(), [0, 0]].concat());
            assert_eq!(call_len(Isa::Avr, &image, 0), expected);
        }
    }
}
