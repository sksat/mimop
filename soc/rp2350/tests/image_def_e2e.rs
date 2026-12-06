//! IMAGE_DEF boot state wins over the generic "lowest PT_LOAD" rule.
//!
//! The ELF `e_entry` here is deliberately unrelated to either boot path:
//! pico-sdk's `_entry_point` re-enters through the boot ROM vector table.

use essiun_rp2350::image_def::XIP_BASE;
use essiun_rp2350::leniency::Leniency;
use essiun_rp2350::system::{CpuCore, Rp2350System};

fn minimal_elf(image: &[u8], paddr: u32, e_entry: u32) -> Vec<u8> {
    let mut elf = Vec::new();
    elf.extend_from_slice(&[0x7F, b'E', b'L', b'F', 1, 1, 1, 0]);
    elf.extend_from_slice(&[0; 8]);
    elf.extend_from_slice(&2u16.to_le_bytes());
    elf.extend_from_slice(&40u16.to_le_bytes()); // EM_ARM
    elf.extend_from_slice(&1u32.to_le_bytes());
    elf.extend_from_slice(&e_entry.to_le_bytes());
    elf.extend_from_slice(&52u32.to_le_bytes()); // e_phoff
    elf.extend_from_slice(&0u32.to_le_bytes()); // e_shoff
    elf.extend_from_slice(&0u32.to_le_bytes()); // e_flags
    elf.extend_from_slice(&52u16.to_le_bytes());
    elf.extend_from_slice(&32u16.to_le_bytes());
    elf.extend_from_slice(&1u16.to_le_bytes()); // e_phnum
    elf.extend_from_slice(&40u16.to_le_bytes());
    elf.extend_from_slice(&0u16.to_le_bytes());
    elf.extend_from_slice(&0u16.to_le_bytes());
    elf.extend_from_slice(&1u32.to_le_bytes()); // PT_LOAD
    elf.extend_from_slice(&84u32.to_le_bytes()); // p_offset
    elf.extend_from_slice(&paddr.to_le_bytes());
    elf.extend_from_slice(&paddr.to_le_bytes());
    elf.extend_from_slice(&(image.len() as u32).to_le_bytes());
    elf.extend_from_slice(&(image.len() as u32).to_le_bytes());
    elf.extend_from_slice(&5u32.to_le_bytes()); // p_flags
    elf.extend_from_slice(&0x1000u32.to_le_bytes()); // p_align
    elf.extend_from_slice(image);
    elf
}

fn put32(buf: &mut [u8], off: usize, val: u32) {
    buf[off..off + 4].copy_from_slice(&val.to_le_bytes());
}

fn image_with_entry_point() -> Vec<u8> {
    let mut xip = vec![0; 0x100];
    // Vector table at the image start differs from ENTRY_POINT on purpose.
    put32(&mut xip, 0, 0x2008_1234);
    put32(&mut xip, 4, 0x1000_012B);
    let off = 0x40;
    put32(&mut xip, off, 0xFFFF_DED3);
    xip[off + 4..off + 8].copy_from_slice(&[0x42, 1, 0x21, 0x10]); // EXE/ARM/RP2350/S
    xip[off + 8..off + 12].copy_from_slice(&[0x44, 4, 0, 0]);
    put32(&mut xip, off + 12, 0x1000_0457);
    put32(&mut xip, off + 16, 0x2008_2000);
    put32(&mut xip, off + 20, 0x2008_1000);
    xip[off + 24..off + 28].copy_from_slice(&[0xFF, 5, 0, 0]);
    put32(&mut xip, off + 28, 0);
    put32(&mut xip, off + 32, 0xAB12_3579);
    xip
}

#[test]
fn image_def_entry_point_overrides_direct_elf_and_e_entry() {
    let elf = minimal_elf(&image_with_entry_point(), XIP_BASE, 0xDEAD_BEE1);
    let mut sys = Rp2350System::new();
    let result = sys.load_elf(&elf).expect("ELF load");
    assert!(
        sys.leniencies()
            .contains(&Leniency::RomLookupIgnoresSecurity)
    );
    assert_eq!(result.entry_point, 0x1000_0456);
    assert_eq!(result.initial_sp, 0x2008_2000);
    assert_eq!(result.vtor, XIP_BASE);
    assert_ne!(
        result.entry_point, 0x1000_012A,
        "DirectElf vector must lose"
    );
    assert_ne!(
        result.entry_point, 0xDEAD_BEE1,
        "e_entry must never be used"
    );

    let CpuCore::Arm(state) = &sys.core0 else {
        panic!("ARM core required");
    };
    assert_eq!(state.reg.pc(), 0x1000_0456);
    assert_eq!(state.reg.sp_main(), 0x2008_2000);
    assert_eq!(state.reg.msplim, 0x2008_1000);
    assert_eq!(sys.scs0.vtor(), XIP_BASE);
}

#[test]
fn bare_metal_elf_keeps_direct_elf_rule() {
    // No block loop: the loader must keep using the lowest PT_LOAD vector.
    let mut xip = vec![0; 0x100];
    put32(&mut xip, 0, 0x2008_1234);
    put32(&mut xip, 4, 0x1000_012B);
    let elf = minimal_elf(&xip, XIP_BASE, 0x1000_012B);
    let mut sys = Rp2350System::new();
    let result = sys.load_elf(&elf).expect("ELF load");
    assert!(
        !sys.leniencies()
            .contains(&Leniency::RomLookupIgnoresSecurity)
    );
    assert_eq!(result.entry_point, 0x1000_012A);
    assert_eq!(result.initial_sp, 0x2008_1234);
    assert_eq!(result.vtor, XIP_BASE);
}

#[test]
fn sram_elf_after_image_def_uses_direct_elf_and_resets_msplim() {
    let mut sys = Rp2350System::new();
    sys.load_elf(&minimal_elf(&image_with_entry_point(), XIP_BASE, 0))
        .expect("IMAGE_DEF ELF load");
    let CpuCore::Arm(state) = &sys.core0 else {
        panic!("ARM core required");
    };
    assert_eq!(state.reg.msplim, 0x2008_1000);

    let sram_base = 0x2000_0000;
    let mut image = vec![0; 8];
    put32(&mut image, 0, 0x2008_3000);
    put32(&mut image, 4, 0x2000_012B);
    let result = sys
        .load_elf(&minimal_elf(&image, sram_base, 0xDEAD_BEE1))
        .expect("SRAM ELF load");

    assert_eq!(result.entry_point, 0x2000_012A);
    assert_eq!(result.initial_sp, 0x2008_3000);
    assert_eq!(result.vtor, sram_base);
    let CpuCore::Arm(state) = &sys.core0 else {
        panic!("ARM core required");
    };
    assert_eq!(state.reg.pc(), 0x2000_012A);
    assert_eq!(state.reg.sp_main(), 0x2008_3000);
    assert_eq!(state.reg.msplim, 0);
    assert_eq!(sys.scs0.vtor(), sram_base);
}

#[test]
fn shorter_xip_elf_after_image_def_uses_direct_elf() {
    let mut sys = Rp2350System::new();
    sys.load_elf(&minimal_elf(&image_with_entry_point(), XIP_BASE, 0))
        .expect("IMAGE_DEF ELF load");

    let mut image = vec![0; 0x20];
    put32(&mut image, 0, 0x2008_4000);
    put32(&mut image, 4, 0x1000_018B);
    let result = sys
        .load_elf(&minimal_elf(&image, XIP_BASE, 0xDEAD_BEE1))
        .expect("short XIP ELF load");

    assert_eq!(result.entry_point, 0x1000_018A);
    assert_eq!(result.initial_sp, 0x2008_4000);
    assert_eq!(result.vtor, XIP_BASE);
    let CpuCore::Arm(state) = &sys.core0 else {
        panic!("ARM core required");
    };
    assert_eq!(state.reg.pc(), 0x1000_018A);
    assert_eq!(state.reg.sp_main(), 0x2008_4000);
    assert_eq!(sys.scs0.vtor(), XIP_BASE);
}
