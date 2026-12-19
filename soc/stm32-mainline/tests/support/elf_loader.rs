//! Included via `#[path]` by `soc/stm32f411/tests/elf_loader.rs` and
//! `soc/stm32f103/tests/elf_loader.rs`. `cargo test -p essiun-stm32-mainline`
//! does not build this module. Each includer must provide `System`, `ElfError`, `INITIAL_SP` and `INVALID_SEGMENT` in `super`.

use super::{ElfError, INITIAL_SP, INVALID_SEGMENT, System};
use essiun_core::time::Tick;

fn elf32(machine: u16, paddr: u32, payload: &[u8], memsz: u32) -> Vec<u8> {
    let mut elf = Vec::new();
    elf.extend_from_slice(&[0x7f, b'E', b'L', b'F', 1, 1, 1, 0]);
    elf.extend_from_slice(&[0; 8]);
    elf.extend_from_slice(&2u16.to_le_bytes());
    elf.extend_from_slice(&machine.to_le_bytes());
    elf.extend_from_slice(&1u32.to_le_bytes());
    elf.extend_from_slice(&paddr.to_le_bytes());
    elf.extend_from_slice(&52u32.to_le_bytes());
    elf.extend_from_slice(&0u32.to_le_bytes());
    elf.extend_from_slice(&0u32.to_le_bytes());
    elf.extend_from_slice(&52u16.to_le_bytes());
    elf.extend_from_slice(&32u16.to_le_bytes());
    elf.extend_from_slice(&1u16.to_le_bytes());
    elf.extend_from_slice(&40u16.to_le_bytes());
    elf.extend_from_slice(&0u16.to_le_bytes());
    elf.extend_from_slice(&0u16.to_le_bytes());
    elf.extend_from_slice(&1u32.to_le_bytes());
    elf.extend_from_slice(&84u32.to_le_bytes());
    elf.extend_from_slice(&paddr.to_le_bytes());
    elf.extend_from_slice(&paddr.to_le_bytes());
    elf.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    elf.extend_from_slice(&memsz.to_le_bytes());
    elf.extend_from_slice(&5u32.to_le_bytes());
    elf.extend_from_slice(&4u32.to_le_bytes());
    elf.extend_from_slice(payload);
    elf
}

fn elf32_segments(segments: &[(u32, u32, &[u8], u32)]) -> Vec<u8> {
    let phnum = segments.len() as u16;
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
    elf.extend_from_slice(&phnum.to_le_bytes());
    elf.extend_from_slice(&40u16.to_le_bytes());
    elf.extend_from_slice(&0u16.to_le_bytes());
    elf.extend_from_slice(&0u16.to_le_bytes());

    let data_start = 52 + 32 * segments.len();
    let mut data_offset = data_start;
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
    let mut v = Vec::new();
    v.extend_from_slice(&INITIAL_SP.to_le_bytes());
    v.extend_from_slice(&0x0800_0009u32.to_le_bytes());
    v.extend_from_slice(&0x200au16.to_le_bytes());
    v
}

fn elf_with_sram(flash: &[u8], sram: &[u8], sram_memsz: u32) -> Vec<u8> {
    let mut elf = elf32(40, 0x0800_0000, flash, flash.len() as u32);
    let payload = elf.split_off(84);
    elf[44..46].copy_from_slice(&2u16.to_le_bytes());
    elf[56..60].copy_from_slice(&116u32.to_le_bytes());
    elf.extend_from_slice(&1u32.to_le_bytes());
    elf.extend_from_slice(&(116u32 + flash.len() as u32).to_le_bytes());
    elf.extend_from_slice(&0x2000_0000u32.to_le_bytes());
    elf.extend_from_slice(&0x2000_0000u32.to_le_bytes());
    elf.extend_from_slice(&(sram.len() as u32).to_le_bytes());
    elf.extend_from_slice(&sram_memsz.to_le_bytes());
    elf.extend_from_slice(&5u32.to_le_bytes());
    elf.extend_from_slice(&4u32.to_le_bytes());
    elf.extend_from_slice(&payload);
    elf.extend_from_slice(sram);
    elf
}

#[test]
fn flash_lma_boots_through_alias() {
    let mut sys = System::new(None);
    let result = sys
        .load_elf(&elf32(40, 0x0800_0000, &vectors(), 10))
        .unwrap();
    assert_eq!(result.entry, 0x0800_0008);
    assert_eq!(result.initial_sp, INITIAL_SP);
    assert_eq!(result.segments_loaded, 1);
    assert_eq!(result.bytes_loaded, 10);
    assert_eq!(sys.peek(0, 4), Some(INITIAL_SP));
    assert!(sys.step_one());
    assert_eq!(sys.cpu().r[0], 10);
}

#[test]
fn loader_rejects_machine_endianness_cross_region_and_flash_tail() {
    let mut sys = System::new(None);
    let machine_error = sys
        .load_elf(&elf32(243, 0x0800_0000, &vectors(), 10))
        .unwrap_err();
    assert!(matches!(machine_error, ElfError::Machine(243)));
    assert_eq!(
        machine_error.to_string(),
        "unsupported ELF machine 243; expected ARM"
    );
    let mut big = elf32(40, 0x0800_0000, &vectors(), 10);
    big[5] = 2;
    assert!(matches!(sys.load_elf(&big), Err(ElfError::Parse(_))));
    assert!(matches!(
        sys.load_elf(&elf32(40, 0x0800_0000, &vectors(), 12)),
        Err(ElfError::Segment(_))
    ));
    assert!(matches!(
        sys.load_elf(&elf32(40, INITIAL_SP - 4, &vectors(), 10)),
        Err(ElfError::Segment(_))
    ));
    assert!(matches!(
        sys.load_elf(&elf32(40, INVALID_SEGMENT, &vectors(), 10)),
        Err(ElfError::Segment(_))
    ));
}

#[test]
fn zero_filesz_flash_lma_segment_is_skipped() {
    let mut sys = System::new(None);
    let vectors = vectors();
    let sram = [0xaa, 0xbb];
    let elf = elf32_segments(&[
        (0x0800_0000, 0x0800_0000, &vectors, vectors.len() as u32),
        (0x2000_1000, 0x0800_8054, &[], 0x3300),
        (0x2000_2000, 0x2000_2000, &sram, sram.len() as u32),
    ]);
    let result = sys.load_elf(&elf).unwrap();
    assert_eq!(result.segments_loaded, 2);
    assert_eq!(result.bytes_loaded, vectors.len() + sram.len());
    assert_eq!(sys.peek(0x2000_2000, 2), Some(0xbbaa));
}

#[test]
fn only_zero_filesz_segments_report_no_segments() {
    let mut sys = System::new(None);
    let elf = elf32_segments(&[(0x2000_1000, 0x0800_8054, &[], 0x3300)]);
    assert!(matches!(sys.load_elf(&elf), Err(ElfError::NoSegments)));
}

#[test]
fn sram_segment_zero_fills_and_survives_initial_cpu_boot() {
    let mut sys = System::new(None);
    let mut vectors = Vec::new();
    vectors.extend_from_slice(&INITIAL_SP.to_le_bytes());
    vectors.extend_from_slice(&0x2000_0001u32.to_le_bytes());
    let result = sys
        .load_elf(&elf_with_sram(&vectors, &0x2005u16.to_le_bytes(), 8))
        .unwrap();
    assert_eq!(result.bytes_loaded, 10);
    assert_eq!(sys.peek(0x2000_0000, 4), Some(0x2005));
    assert_eq!(sys.peek(0x2000_0004, 4), Some(0));
    assert!(sys.step_one());
    assert_eq!(sys.cpu().r[0], 5);
}

#[test]
fn second_elf_erases_old_flash_tail_and_restarts_time() {
    let mut sys = System::new(None);
    let mut long = vectors();
    long.extend_from_slice(&[0x12, 0x34, 0x56, 0x78]);
    sys.load_elf(&elf32(40, 0x0800_0000, &long, long.len() as u32))
        .unwrap();
    assert!(sys.step_one());
    assert_eq!(sys.current_tick(), Tick(1));
    assert_eq!(sys.peek(0x0800_000a, 4), Some(0x7856_3412));
    let short = vectors();
    sys.load_elf(&elf32(40, 0x0800_0000, &short, short.len() as u32))
        .unwrap();
    assert_eq!(sys.current_tick(), Tick(0));
    assert_eq!(sys.executed_instructions(), 0);
    assert_eq!(sys.peek(0x0800_000a, 4), Some(0xffff_ffff));
}
