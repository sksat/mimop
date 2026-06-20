//! Intel HEX file parser.
//!
//! Intel HEX is a text-based file format that encodes binary data as ASCII hex,
//! organized into records. Each record starts with `:` and ends with a 1-byte
//! checksum that makes the sum of all bytes (excluding the leading `:`) zero
//! modulo 256.
//!
//! Record layout (after the leading `:`, all values hex-encoded):
//!
//! ```text
//! :LL AAAA TT DD...DD CC
//!  ^   ^   ^   ^      ^
//!  |   |   |   |      checksum (1 byte)
//!  |   |   |   data bytes (LL bytes)
//!  |   |   record type (1 byte)
//!  |   address (2 bytes, big-endian)
//!  byte count (1 byte)
//! ```
//!
//! Supported record types:
//!
//! * `0x00` Data
//! * `0x01` End of File (EOF)
//! * `0x02` Extended Segment Address (segment << 4 forms the base address;
//!   used by AVR / 8086-style toolchains)
//! * `0x03` Start Segment Address — accepted as an entry-point hint
//! * `0x04` Extended Linear Address (upper << 16 forms the 32-bit base address;
//!   used by 32-bit ARM toolchains)
//! * `0x05` Start Linear Address — accepted as an entry-point hint
//!
//! The parser is pure / deterministic (no I/O, no time) and SoC-agnostic.

use core::num::ParseIntError;

/// Parse error from [`parse`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HexError {
    /// A record line did not start with `:`.
    MissingStartCode { line: usize },
    /// A line contained an odd number of hex digits or was too short to contain
    /// the byte count + address + record type + checksum.
    InvalidLength { line: usize, len: usize },
    /// A hex digit pair could not be decoded.
    InvalidHex {
        line: usize,
        column: usize,
        source: ParseIntError,
    },
    /// The declared data byte count (LL) didn't match the actual data bytes
    /// available in the record.
    LengthMismatch {
        line: usize,
        declared: usize,
        actual: usize,
    },
    /// The 1-byte checksum did not match the sum of all preceding bytes.
    ChecksumMismatch {
        line: usize,
        expected: u8,
        actual: u8,
    },
    /// Record type byte was not one of the supported values 0x00..=0x05.
    UnknownRecordType { line: usize, ty: u8 },
    /// Extended Segment Address (02) or Linear Address (04) record had a
    /// payload of the wrong size (must be 2 bytes).
    InvalidExtendedAddress { line: usize, len: usize },
    /// Start Segment / Linear Address records had a payload of the wrong size
    /// (must be 4 bytes).
    InvalidStartAddress { line: usize, len: usize },
    /// The file ended without an EOF record. Note: a missing EOF is tolerated;
    /// this variant is reserved for stricter parsers.
    #[allow(dead_code)]
    MissingEof,
}

impl core::fmt::Display for HexError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::MissingStartCode { line } => {
                write!(f, "line {}: record does not start with ':'", line)
            }
            Self::InvalidLength { line, len } => {
                write!(f, "line {}: record too short ({} chars)", line, len)
            }
            Self::InvalidHex {
                line,
                column,
                source,
            } => {
                write!(f, "line {} col {}: invalid hex ({})", line, column, source)
            }
            Self::LengthMismatch {
                line,
                declared,
                actual,
            } => write!(
                f,
                "line {}: declared byte count {} != actual {}",
                line, declared, actual
            ),
            Self::ChecksumMismatch {
                line,
                expected,
                actual,
            } => write!(
                f,
                "line {}: checksum mismatch (expected 0x{:02X}, got 0x{:02X})",
                line, expected, actual
            ),
            Self::UnknownRecordType { line, ty } => {
                write!(f, "line {}: unknown record type 0x{:02X}", line, ty)
            }
            Self::InvalidExtendedAddress { line, len } => write!(
                f,
                "line {}: extended-address record payload must be 2 bytes (got {})",
                line, len
            ),
            Self::InvalidStartAddress { line, len } => write!(
                f,
                "line {}: start-address record payload must be 4 bytes (got {})",
                line, len
            ),
            Self::MissingEof => write!(f, "missing EOF (:00000001FF) record"),
        }
    }
}

impl std::error::Error for HexError {}

/// One contiguous data block emitted by the parser. Adjacent records in the
/// source file are *not* coalesced — each Data record yields one [`HexBlock`].
/// Callers can merge / sort as needed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HexBlock {
    /// Full physical address (16-bit record address combined with any
    /// extended-address base in effect at parse time).
    pub address: u32,
    /// Raw bytes from this record's data payload.
    pub bytes: Vec<u8>,
}

/// Optional entry-point hint extracted from a `03` / `05` start-address record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartAddress {
    /// `03` Start Segment Address — `(cs << 4) + ip` style.
    Segment { cs: u16, ip: u16 },
    /// `05` Start Linear Address — full 32-bit entry point (typically used by
    /// 32-bit ARM toolchains to record `Reset_Handler`).
    Linear(u32),
}

/// Result of parsing an Intel HEX file.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct HexImage {
    /// Data blocks in source order.
    pub blocks: Vec<HexBlock>,
    /// Entry point hint from a Start-Address record, if any.
    pub start: Option<StartAddress>,
    /// `true` if an EOF (`01`) record was seen. Some toolchains omit it; the
    /// parser does not require it, but callers may want to warn.
    pub saw_eof: bool,
}

impl HexImage {
    /// Total number of data bytes across all blocks.
    pub fn total_bytes(&self) -> usize {
        self.blocks.iter().map(|b| b.bytes.len()).sum()
    }
}

/// Parse an Intel HEX text into a [`HexImage`].
///
/// Empty lines and trailing whitespace are tolerated. Both `\n` and `\r\n` line
/// endings are accepted. Records after a `01` EOF marker are *not* parsed
/// (matches avr-objcopy / avrdude behavior).
pub fn parse(text: &str) -> Result<HexImage, HexError> {
    let mut image = HexImage::default();
    let mut base_addr: u32 = 0;

    for (idx, raw_line) in text.lines().enumerate() {
        let line_no = idx + 1;
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let record = parse_record(line, line_no)?;
        match record.ty {
            0x00 => {
                let address = base_addr.wrapping_add(record.address as u32);
                image.blocks.push(HexBlock {
                    address,
                    bytes: record.data,
                });
            }
            0x01 => {
                image.saw_eof = true;
                break;
            }
            0x02 => {
                if record.data.len() != 2 {
                    return Err(HexError::InvalidExtendedAddress {
                        line: line_no,
                        len: record.data.len(),
                    });
                }
                let seg = u16::from_be_bytes([record.data[0], record.data[1]]);
                base_addr = (seg as u32) << 4;
            }
            0x03 => {
                if record.data.len() != 4 {
                    return Err(HexError::InvalidStartAddress {
                        line: line_no,
                        len: record.data.len(),
                    });
                }
                let cs = u16::from_be_bytes([record.data[0], record.data[1]]);
                let ip = u16::from_be_bytes([record.data[2], record.data[3]]);
                image.start = Some(StartAddress::Segment { cs, ip });
            }
            0x04 => {
                if record.data.len() != 2 {
                    return Err(HexError::InvalidExtendedAddress {
                        line: line_no,
                        len: record.data.len(),
                    });
                }
                let upper = u16::from_be_bytes([record.data[0], record.data[1]]);
                base_addr = (upper as u32) << 16;
            }
            0x05 => {
                if record.data.len() != 4 {
                    return Err(HexError::InvalidStartAddress {
                        line: line_no,
                        len: record.data.len(),
                    });
                }
                let addr = u32::from_be_bytes([
                    record.data[0],
                    record.data[1],
                    record.data[2],
                    record.data[3],
                ]);
                image.start = Some(StartAddress::Linear(addr));
            }
            other => {
                return Err(HexError::UnknownRecordType {
                    line: line_no,
                    ty: other,
                });
            }
        }
    }

    Ok(image)
}

struct RawRecord {
    address: u16,
    ty: u8,
    data: Vec<u8>,
}

fn parse_record(line: &str, line_no: usize) -> Result<RawRecord, HexError> {
    let bytes = line.as_bytes();
    if bytes.first() != Some(&b':') {
        return Err(HexError::MissingStartCode { line: line_no });
    }
    // Strip the ':' and require an even number of hex digits.
    let hex = &line[1..];
    if !hex.len().is_multiple_of(2) {
        return Err(HexError::InvalidLength {
            line: line_no,
            len: line.len(),
        });
    }
    // Need at least byte_count(1) + address(2) + type(1) + checksum(1) = 5
    // bytes after ':' (10 hex chars).
    if hex.len() < 10 {
        return Err(HexError::InvalidLength {
            line: line_no,
            len: line.len(),
        });
    }

    let raw = decode_hex(hex, line_no, 1)?;
    let declared = raw[0] as usize;
    // raw layout: [count, addr_hi, addr_lo, type, data..., checksum]
    let expected_len = 1 + 2 + 1 + declared + 1;
    if raw.len() != expected_len {
        return Err(HexError::LengthMismatch {
            line: line_no,
            declared,
            actual: raw.len().saturating_sub(5),
        });
    }

    // Checksum: two's complement of the sum of all preceding bytes; equivalently,
    // the sum of *all* bytes (data + checksum) is 0 mod 256.
    let sum = raw[..raw.len() - 1]
        .iter()
        .fold(0u8, |a, b| a.wrapping_add(*b));
    let want = raw[raw.len() - 1];
    let computed = (0u8).wrapping_sub(sum);
    if computed != want {
        return Err(HexError::ChecksumMismatch {
            line: line_no,
            expected: computed,
            actual: want,
        });
    }

    let address = u16::from_be_bytes([raw[1], raw[2]]);
    let ty = raw[3];
    let data = raw[4..4 + declared].to_vec();
    Ok(RawRecord { address, ty, data })
}

fn decode_hex(hex: &str, line_no: usize, col_offset: usize) -> Result<Vec<u8>, HexError> {
    // Work purely at the byte level. Slicing `&hex[i..i+2]` would panic on
    // non-char-boundary indices if the input contains multi-byte UTF-8 (a
    // malformed but reachable case for user-supplied .hex files). We validate
    // each byte as an ASCII hex digit individually instead.
    let bytes = hex.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    let mut i = 0;
    while i + 1 < bytes.len() {
        let hi = decode_nibble(bytes[i]).ok_or_else(|| invalid_hex_err(line_no, col_offset + i))?;
        let lo =
            decode_nibble(bytes[i + 1]).ok_or_else(|| invalid_hex_err(line_no, col_offset + i))?;
        out.push((hi << 4) | lo);
        i += 2;
    }
    Ok(out)
}

#[inline]
fn decode_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(10 + (b - b'a')),
        b'A'..=b'F' => Some(10 + (b - b'A')),
        _ => None,
    }
}

#[inline]
fn invalid_hex_err(line: usize, column: usize) -> HexError {
    // Synthesize a ParseIntError by trying to parse an empty string. We do
    // this so the public error variant keeps its existing shape (a real
    // `ParseIntError`) without breaking downstream matches.
    let source = u8::from_str_radix("", 16).unwrap_err();
    HexError::InvalidHex {
        line,
        column,
        source,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    // Encode a single Data record (00) at `addr16` from `data`.
    fn enc_data(addr16: u16, data: &[u8]) -> String {
        encode_record(0x00, addr16, data)
    }

    // Encode an arbitrary record type with the right checksum.
    fn encode_record(ty: u8, addr16: u16, data: &[u8]) -> String {
        let mut bytes = Vec::with_capacity(5 + data.len());
        bytes.push(data.len() as u8);
        bytes.extend_from_slice(&addr16.to_be_bytes());
        bytes.push(ty);
        bytes.extend_from_slice(data);
        let sum = bytes.iter().fold(0u8, |a, b| a.wrapping_add(*b));
        let cs = (0u8).wrapping_sub(sum);
        bytes.push(cs);
        let mut s = String::with_capacity(1 + bytes.len() * 2);
        s.push(':');
        for b in bytes {
            s.push_str(&format!("{:02X}", b));
        }
        s
    }

    const EOF: &str = ":00000001FF";

    #[test]
    fn parses_single_data_record() {
        let line = enc_data(0x0010, &[0xDE, 0xAD, 0xBE, 0xEF]);
        let text = format!("{}\n{}\n", line, EOF);
        let img = parse(&text).unwrap();
        assert!(img.saw_eof);
        assert_eq!(img.blocks.len(), 1);
        assert_eq!(img.blocks[0].address, 0x0010);
        assert_eq!(img.blocks[0].bytes, vec![0xDE, 0xAD, 0xBE, 0xEF]);
        assert_eq!(img.total_bytes(), 4);
    }

    #[test]
    fn parses_multiple_data_records() {
        let l1 = enc_data(0x0000, &[0x01, 0x02]);
        let l2 = enc_data(0x0002, &[0x03, 0x04]);
        let text = format!("{}\n{}\n{}\n", l1, l2, EOF);
        let img = parse(&text).unwrap();
        assert_eq!(img.blocks.len(), 2);
        assert_eq!(img.blocks[0].address, 0x0000);
        assert_eq!(img.blocks[1].address, 0x0002);
        assert_eq!(img.total_bytes(), 4);
    }

    #[test]
    fn extended_linear_address_shifts_base_by_16() {
        // ELA upper = 0x0001 -> base = 0x0001_0000
        let ela = encode_record(0x04, 0x0000, &[0x00, 0x01]);
        let data = enc_data(0x1234, &[0xAA, 0xBB]);
        let text = format!("{}\n{}\n{}\n", ela, data, EOF);
        let img = parse(&text).unwrap();
        assert_eq!(img.blocks.len(), 1);
        assert_eq!(img.blocks[0].address, 0x0001_1234);
    }

    #[test]
    fn extended_segment_address_shifts_base_by_4() {
        // ESA seg = 0x1000 -> base = 0x0001_0000
        let esa = encode_record(0x02, 0x0000, &[0x10, 0x00]);
        let data = enc_data(0x0100, &[0x55]);
        let text = format!("{}\n{}\n{}\n", esa, data, EOF);
        let img = parse(&text).unwrap();
        assert_eq!(img.blocks[0].address, 0x0001_0100);
    }

    #[test]
    fn eof_terminates_parsing_even_with_more_records() {
        let l1 = enc_data(0x0000, &[0x42]);
        // After EOF, this would-be-bad record must be ignored entirely.
        let l_after = ":01000000007F"; // wrong checksum but unreachable
        let text = format!("{}\n{}\n{}\n", l1, EOF, l_after);
        let img = parse(&text).unwrap();
        assert!(img.saw_eof);
        assert_eq!(img.blocks.len(), 1);
        assert_eq!(img.blocks[0].bytes, vec![0x42]);
    }

    #[test]
    fn checksum_mismatch_is_reported() {
        // Hand-crafted Data record with wrong final byte.
        let text = ":04001000DEADBEEF00\n:00000001FF\n";
        let err = parse(text).unwrap_err();
        assert!(
            matches!(err, HexError::ChecksumMismatch { .. }),
            "got {:?}",
            err
        );
    }

    #[test]
    fn invalid_hex_is_reported() {
        let text = ":0G000001FF\n";
        let err = parse(text).unwrap_err();
        assert!(matches!(err, HexError::InvalidHex { .. }), "got {:?}", err);
    }

    #[test]
    fn record_too_short_is_reported() {
        let text = ":01\n";
        let err = parse(text).unwrap_err();
        assert!(
            matches!(err, HexError::InvalidLength { .. }),
            "got {:?}",
            err
        );
    }

    #[test]
    fn odd_hex_length_is_reported() {
        let text = ":0\n"; // Length 1 after ':' -> odd
        let err = parse(text).unwrap_err();
        assert!(matches!(err, HexError::InvalidLength { .. }));
    }

    #[test]
    fn missing_start_code_is_reported() {
        // After ':' is required at start; bad first char.
        let text = "X0000000100\n";
        let err = parse(text).unwrap_err();
        assert!(
            matches!(err, HexError::MissingStartCode { .. }),
            "got {:?}",
            err
        );
    }

    #[test]
    fn unknown_record_type_is_reported() {
        // Record type 0x06 — unknown. Build it with the right checksum.
        let line = encode_record(0x06, 0x0000, &[]);
        let text = format!("{}\n", line);
        let err = parse(&text).unwrap_err();
        assert!(
            matches!(err, HexError::UnknownRecordType { ty: 0x06, .. }),
            "got {:?}",
            err
        );
    }

    #[test]
    fn declared_length_mismatch_is_reported() {
        // Declare 4 data bytes but only provide 2 -> length mismatch.
        // Compute a syntactically-valid checksum from the actually-present
        // bytes so the parser reaches the length check first.
        let raw: [u8; 6] = [0x04, 0x00, 0x10, 0x00, 0xAA, 0xBB];
        let sum = raw.iter().fold(0u8, |a, b| a.wrapping_add(*b));
        let cs = (0u8).wrapping_sub(sum);
        let mut s = String::from(":");
        for b in raw.iter().chain(core::iter::once(&cs)) {
            s.push_str(&format!("{:02X}", b));
        }
        s.push('\n');
        let err = parse(&s).unwrap_err();
        assert!(
            matches!(err, HexError::LengthMismatch { .. }),
            "got {:?}",
            err
        );
    }

    #[test]
    fn crlf_and_blank_lines_are_tolerated() {
        let l1 = enc_data(0x0000, &[0x11, 0x22]);
        let text = format!("\r\n  \r\n{}\r\n\r\n{}\r\n", l1, EOF);
        let img = parse(&text).unwrap();
        assert_eq!(img.blocks[0].bytes, vec![0x11, 0x22]);
        assert!(img.saw_eof);
    }

    #[test]
    fn lowercase_hex_digits_are_accepted() {
        // Same as enc_data(0x0010, &[0xde,0xad]) but lowercase.
        // sum = 02+00+10+00+de+ad = 0x19D (low byte 0x9D); 2's compl = 0x63.
        let line = ":02001000dead63";
        let text = format!("{}\n{}\n", line, EOF);
        let img = parse(&text).unwrap();
        assert_eq!(img.blocks[0].bytes, vec![0xDE, 0xAD]);
    }

    #[test]
    fn start_linear_address_captured_as_entry_hint() {
        let sla = encode_record(0x05, 0x0000, &[0x00, 0x00, 0x01, 0x00]);
        let text = format!("{}\n{}\n", sla, EOF);
        let img = parse(&text).unwrap();
        assert_eq!(img.start, Some(StartAddress::Linear(0x0000_0100)));
    }

    #[test]
    fn start_segment_address_captured_as_entry_hint() {
        let ssa = encode_record(0x03, 0x0000, &[0x12, 0x34, 0x56, 0x78]);
        let text = format!("{}\n{}\n", ssa, EOF);
        let img = parse(&text).unwrap();
        assert_eq!(
            img.start,
            Some(StartAddress::Segment {
                cs: 0x1234,
                ip: 0x5678,
            })
        );
    }

    #[test]
    fn non_ascii_input_returns_error_without_panic() {
        // Japanese characters in the middle of a record — must not panic from
        // a non-char-boundary str slice. 'あ' is 3 bytes in UTF-8; using one
        // 3-byte char + one 3-byte char = 6 bytes (even), so the parser will
        // reach decode_hex and previously panicked on a non-char-boundary
        // slice. Should now return InvalidHex.
        let text = ":10000000あい12345678901234567800\n";
        let err = parse(text).unwrap_err();
        assert!(matches!(err, HexError::InvalidHex { .. }), "got {:?}", err);
    }

    #[test]
    fn non_ascii_emoji_returns_error_without_panic() {
        // 4-byte UTF-8 (emoji) embedded in record body.
        let text = ":1000000012345678🎉00\n";
        let err = parse(text).unwrap_err();
        assert!(matches!(err, HexError::InvalidHex { .. }), "got {:?}", err);
    }

    #[test]
    fn non_ascii_latin1_extended_returns_error_without_panic() {
        // 2-byte UTF-8 (Latin-1 supplement, e.g. ñ = 0xC3 0xB1).
        // After ':' strip, the byte index ends up odd-aligned vs the multibyte
        // char boundary, which previously panicked on str slice.
        let text = ":10000000ñ12345678901234567800\n";
        // Either InvalidHex or InvalidLength is acceptable — important thing
        // is no panic.
        let res = parse(text);
        assert!(res.is_err(), "expected error, got {:?}", res);
    }

    #[test]
    fn utf8_bom_in_input_returns_error_without_panic() {
        // UTF-8 BOM (EF BB BF) before content — first line starts with non-':'
        // bytes; should produce MissingStartCode without panic.
        let text = "\u{FEFF}:10000000DEADBEEFDEADBEEFDEADBEEFDEADBEEF20\n:00000001FF\n";
        let res = parse(text);
        assert!(res.is_err(), "expected error, got {:?}", res);
    }

    #[test]
    fn multibyte_char_boundary_does_not_panic() {
        // Construct a record whose multibyte char straddles the i..i+2 slice
        // boundary in decode_hex. The leading 'A' makes the next char start at
        // an odd byte offset relative to the pair scan; the 'あ' (3 bytes)
        // then straddles a 2-byte hex pair window.
        let text = ":A0000000A1あ\n";
        let res = parse(text);
        assert!(res.is_err(), "expected error, got {:?}", res);
    }

    #[test]
    fn no_eof_is_tolerated() {
        // Some toolchains omit the trailing EOF marker; we still parse what's
        // there and set saw_eof = false.
        let line = enc_data(0x0000, &[0x99]);
        let img = parse(&line).unwrap();
        assert!(!img.saw_eof);
        assert_eq!(img.blocks.len(), 1);
    }

    // Round-trip: any byte vector encoded as one or more Data records parses
    // back to exactly those bytes.
    proptest! {
        #[test]
        fn roundtrip_arbitrary_bytes(data in proptest::collection::vec(any::<u8>(), 0..256)) {
            // Emit in 16-byte chunks like avr-objcopy.
            let mut text = String::new();
            for (i, chunk) in data.chunks(16).enumerate() {
                let addr = (i * 16) as u16;
                text.push_str(&encode_record(0x00, addr, chunk));
                text.push('\n');
            }
            text.push_str(EOF);
            text.push('\n');

            let img = parse(&text).unwrap();
            let flat: Vec<u8> = img.blocks.iter().flat_map(|b| b.bytes.clone()).collect();
            prop_assert_eq!(flat, data);
        }
    }
}
