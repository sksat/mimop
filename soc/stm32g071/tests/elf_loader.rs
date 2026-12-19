use essiun_stm32g071::{elf::ElfError, system::Stm32g071System as System};

const INITIAL_SP: u32 = 0x2000_8000;

fn elf32_segments(segments: &[(u32, u32, &[u8], u32)]) -> Vec<u8> {
    let mut elf = Vec::new();
    elf.extend_from_slice(&[0x7f, b'E', b'L', b'F', 1, 1, 1, 0]);
    elf.extend_from_slice(&[0; 8]);
    elf.extend_from_slice(&2u16.to_le_bytes());
    elf.extend_from_slice(&40u16.to_le_bytes());
    elf.extend_from_slice(&1u32.to_le_bytes());
    elf.extend_from_slice(&0u32.to_le_bytes());
    elf.extend_from_slice(&52u32.to_le_bytes());
    elf.extend_from_slice(&0u32.to_le_bytes());
    elf.extend_from_slice(&0u32.to_le_bytes());
    elf.extend_from_slice(&52u16.to_le_bytes());
    elf.extend_from_slice(&32u16.to_le_bytes());
    elf.extend_from_slice(&(segments.len() as u16).to_le_bytes());
    elf.extend_from_slice(&40u16.to_le_bytes());
    elf.extend_from_slice(&0u16.to_le_bytes());
    elf.extend_from_slice(&0u16.to_le_bytes());
    let mut data_offset = 52 + 32 * segments.len();
    for &(vaddr, paddr, payload, memsz) in segments {
        elf.extend_from_slice(&1u32.to_le_bytes());
        elf.extend_from_slice(&(data_offset as u32).to_le_bytes());
        elf.extend_from_slice(&vaddr.to_le_bytes());
        elf.extend_from_slice(&paddr.to_le_bytes());
        elf.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        elf.extend_from_slice(&memsz.to_le_bytes());
        elf.extend_from_slice(&5u32.to_le_bytes());
        elf.extend_from_slice(&4u32.to_le_bytes());
        data_offset += payload.len();
    }
    for &(_, _, payload, _) in segments {
        elf.extend_from_slice(payload);
    }
    elf
}

fn vectors() -> Vec<u8> {
    let mut data = Vec::new();
    data.extend_from_slice(&INITIAL_SP.to_le_bytes());
    data.extend_from_slice(&0x0800_0009u32.to_le_bytes());
    data
}

#[test]
fn zero_filesz_flash_lma_segment_is_skipped() {
    let mut sys = System::new(None);
    let vectors = vectors();
    let sram = [0xaa, 0xbb];
    let elf = elf32_segments(&[
        (0x0800_0000, 0x0800_0000, &vectors, vectors.len() as u32),
        (0x2000_5000, 0x0801_5054, &[], 0x3300),
        (0x2000_6000, 0x2000_6000, &sram, sram.len() as u32),
    ]);
    let result = sys.load_elf(&elf).unwrap();
    assert_eq!(result.segments_loaded, 2);
    assert_eq!(result.bytes_loaded, vectors.len() + sram.len());
    assert_eq!(sys.peek(0x2000_6000, 2), Some(0xbbaa));
}

#[test]
fn flash_partial_tail_still_errors() {
    let mut sys = System::new(None);
    let vectors = vectors();
    let elf = elf32_segments(&[(0x0800_0000, 0x0800_0000, &vectors, vectors.len() as u32 + 1)]);
    assert!(matches!(sys.load_elf(&elf), Err(ElfError::Segment(_))));
}

#[test]
fn only_zero_filesz_segments_report_no_segments() {
    let mut sys = System::new(None);
    let elf = elf32_segments(&[(0x2000_5000, 0x0801_5054, &[], 0x3300)]);
    assert!(matches!(sys.load_elf(&elf), Err(ElfError::NoSegments)));
}
