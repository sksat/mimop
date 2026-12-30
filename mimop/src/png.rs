//! PNG RGB8 with unfiltered rows and RFC 1951 §3.2.4 stored blocks.
use mimop_core::board_io::Framebuffer;
fn crc(data: &[u8]) -> u32 {
    let mut c = !0u32;
    for &byte in data {
        c ^= u32::from(byte);
        for _ in 0..8 {
            c = (c >> 1) ^ if c & 1 != 0 { 0xedb88320 } else { 0 };
        }
    }
    !c
}
fn chunk(out: &mut Vec<u8>, tag: &[u8; 4], bytes: &[u8]) {
    out.extend((bytes.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend(tag);
    out.extend(bytes);
    out.extend(crc(&out[start..]).to_be_bytes());
}
pub fn png(f: &Framebuffer<'_>) -> Vec<u8> {
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = Vec::new();
    header.extend(u32::from(f.width).to_be_bytes());
    header.extend(u32::from(f.height).to_be_bytes());
    header.extend([8, 2, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &header);
    let mut raw = Vec::new();
    for row in f.rgb888.chunks_exact(usize::from(f.width) * 3) {
        raw.push(0);
        raw.extend(row);
    }
    if !f.display_on || !f.backlight {
        raw.fill(0);
    }
    let mut z = vec![0x78, 1];
    let mut blocks = raw.chunks(65535).peekable();
    while let Some(block) = blocks.next() {
        let len = block.len() as u16;
        z.push(u8::from(blocks.peek().is_none()));
        z.extend(len.to_le_bytes());
        z.extend((!len).to_le_bytes());
        z.extend(block);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for byte in raw {
        a = (a + u32::from(byte)) % 65521;
        b = (b + a) % 65521;
    }
    z.extend(((b << 16) | a).to_be_bytes());
    chunk(&mut out, b"IDAT", &z);
    chunk(&mut out, b"IEND", &[]);
    out
}
#[test]
fn rgb_scanline_and_checksums() {
    assert_eq!(crc(b"123456789"), 0xcbf43926);
    let f = Framebuffer {
        width: 1,
        height: 1,
        rgb888: &[255, 0, 0],
        frame_counter: 1,
        display_on: true,
        backlight: true,
    };
    let data = png(&f);
    assert_eq!(&data[..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(&data[48..52], &[0, 255, 0, 0]);
    assert_eq!(&data[52..56], &[3, 1, 1, 0]);
}
