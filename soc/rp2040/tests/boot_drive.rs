//! BOOTSEL mode without a mask ROM image (RP2040 §2.8.4).
use mimop::{state::SaveState, time::Tick};
use mimop_rp_common::usb::uf2::{self, PAGE};
use mimop_rp2040::system::Rp2040System;

const FAMILY: u32 = 0xe48b_ff56;
const FLASH: u32 = 0x1000_0000;
const MARK: u32 = 0x2000_1000;

/// Sets bits of the word at `MARK` and sleeps.
fn code(bits: u8) -> Vec<u8> {
    let code = [
        0x4803, // ldr r0, =MARK
        0x6801, // ldr r1, [r0]
        0x2200 | u16::from(bits),
        0x4311, // orrs r1, r2
        0x6001, // str r1, [r0]
        0xbf30, // 1: wfi
        0xe7fd, // b 1b
        0xbf00,
    ];
    let mut bytes: Vec<u8> = code.iter().flat_map(|h| h.to_le_bytes()).collect();
    bytes.extend(MARK.to_le_bytes());
    bytes
}
fn page(bytes: &[u8]) -> [u8; PAGE] {
    let mut page = [0xa5; PAGE];
    page[..bytes.len()].copy_from_slice(bytes);
    page
}
fn program(bits: u8) -> Vec<u8> {
    let mut image = [0x2004_0000, FLASH + 9].map(u32::to_le_bytes).concat();
    image.extend(code(bits));
    uf2::write(FAMILY, &[(FLASH, &page(&image))])
}
fn advance(s: &mut Rp2040System) {
    s.run_until(Tick(s.current_tick.0 + 10_000));
    assert!(!s.is_halted(), "{}", s.debug_summary());
}
fn mark(s: &Rp2040System) -> u32 {
    s.bus.sram().read32(MARK).unwrap()
}
fn in_bootsel_mode(bits: u8) -> Rp2040System {
    let mut s = Rp2040System::new();
    s.load_uf2(&program(bits)).unwrap();
    advance(&mut s);
    assert_eq!(mark(&s), u32::from(bits));
    assert_eq!(s.boot_drive(), None);
    s.set_bootsel(true);
    s.run_pin_reset();
    s.set_bootsel(false);
    advance(&mut s);
    assert_eq!(s.boot_drive(), Some("RPI-RP2"));
    s
}
/// `reset_usb_boot` from the function table of the ROM.
fn reset_usb_boot(s: &Rp2040System) -> u32 {
    let rom = s.bus.rom();
    let mut entry = u32::from(rom.read16(0x14).unwrap());
    while rom.read16(entry) != Some(u16::from_le_bytes(*b"UB")) {
        entry += 4;
    }
    u32::from(rom.read16(entry + 2).unwrap()) & !1
}

#[test]
fn a_uf2_file_replaces_the_program() {
    let mut s = in_bootsel_mode(1);
    let time = s.current_tick;
    s.copy_to_boot_drive(&program(2)).unwrap();
    assert_eq!(s.boot_drive(), None);
    advance(&mut s);
    // SRAM keeps its contents, and time goes on.
    assert_eq!(mark(&s), 3);
    assert!(s.current_tick > time);
    assert!(s.copy_to_boot_drive(&program(4)).is_err());
    s.run_pin_reset();
    assert_eq!(s.boot_drive(), None);
}

#[test]
fn a_file_with_data_keeps_the_program() {
    let mut s = in_bootsel_mode(1);
    s.bus.sram_mut().load(MARK, &[0; 4]);
    let data = [0x5a; PAGE];
    s.copy_to_boot_drive(&uf2::write(FAMILY, &[(FLASH + 0x1_0100, &data)]))
        .unwrap();
    advance(&mut s);
    assert_eq!(mark(&s), 1);
    let flash = s.bus.flash().as_slice();
    assert!(flash[0x1_0000..0x1_0100].iter().all(|&b| b == 0xff));
    assert_eq!(flash[0x1_0100..0x1_0200], data);
    assert_eq!(s.bus.xip().read32(FLASH + 0x1_0100), Some(0x5a5a_5a5a));
}

#[test]
fn a_file_for_ram_starts_at_its_lowest_address() {
    let mut s = in_bootsel_mode(1);
    let (first, last) = (page(&code(4)), page(&[]));
    let file = uf2::write(FAMILY, &[(0x2000_2100, &last), (0x2000_2000, &first)]);
    s.copy_to_boot_drive(&file).unwrap();
    advance(&mut s);
    assert_eq!(mark(&s), 5);
    assert_eq!(s.core0.cpu.pc & !0xff, 0x2000_2000);
    // The flash still has its program.
    s.bus.sram_mut().load(MARK, &[0; 4]);
    s.run_pin_reset();
    advance(&mut s);
    assert_eq!(mark(&s), 1);

    let mut s = Rp2040System::new();
    s.load_uf2(&file).unwrap();
    advance(&mut s);
    assert_eq!(mark(&s), 4);
}

#[test]
fn a_boot2_stage_stands_before_the_vector_table() {
    let mut boot2 = [0x55; PAGE];
    let crc = mimop_rp2040::boot2::boot2_crc32(&boot2[..252]);
    boot2[252..].copy_from_slice(&crc.to_le_bytes());
    let mut table = [0x2004_0000u32, FLASH + 0x109]
        .map(u32::to_le_bytes)
        .concat();
    table.extend(code(2));
    let file = uf2::write(FAMILY, &[(FLASH, &boot2), (FLASH + 0x100, &page(&table))]);
    let mut loaded = Rp2040System::new();
    loaded.load_uf2(&file).unwrap();
    let mut copied = in_bootsel_mode(1);
    copied.copy_to_boot_drive(&file).unwrap();
    for (s, bits) in [(&mut loaded, 2), (&mut copied, 3)] {
        advance(s);
        assert_eq!(mark(s), bits);
        assert_eq!(s.core0.scs.nvic.read_reg(0xe000_ed08), Some(FLASH + 0x100));
    }
}

#[test]
fn unusable_files_change_nothing() {
    let mut s = in_bootsel_mode(1);
    let before = s.save_state().unwrap();
    let pages = [(FLASH, &[1; PAGE]), (FLASH + 0x100, &[2; PAGE])];
    let other = uf2::write(0xe48b_ff59, &pages);
    let half = &uf2::write(FAMILY, &pages)[..512];
    for (file, message) in [
        (&other[..], "is for another chip, not for the RP2040"),
        (half, "has only 1 of its 2 blocks"),
        (b"\x7fELF", "not a UF2 file"),
    ] {
        let error = s.copy_to_boot_drive(file).unwrap_err();
        assert!(error.contains(message), "{error}");
        assert!(s.save_state().unwrap() == before);
    }
}

#[test]
fn a_chip_without_a_program_starts_in_bootsel_mode() {
    let mut s = Rp2040System::new();
    s.run_pin_reset();
    advance(&mut s);
    assert_eq!(s.boot_drive(), Some("RPI-RP2"));
    // Flash without a program changes nothing about that.
    let data = [(FLASH + 0x1000, &[0; PAGE])];
    s.copy_to_boot_drive(&uf2::write(FAMILY, &data)).unwrap();
    advance(&mut s);
    assert_eq!(s.boot_drive(), Some("RPI-RP2"));
    s.copy_to_boot_drive(&program(1)).unwrap();
    advance(&mut s);
    assert_eq!(mark(&s), 1);
}

#[test]
fn firmware_enters_bootsel_mode() {
    let mut s = Rp2040System::new();
    s.load_uf2(&program(1)).unwrap();
    advance(&mut s);
    let function = reset_usb_boot(&s);
    s.core0.cpu.pc = function;
    s.core0.cpu.r[1] = 0;
    s.core0.set_wfi_sleeping(false);
    advance(&mut s);
    assert_eq!(s.boot_drive(), Some("RPI-RP2"));
    s.copy_to_boot_drive(&program(2)).unwrap();
    advance(&mut s);
    assert_eq!(mark(&s), 3);

    // The PICOBOOT interface alone needs the ROM.
    s.core0.cpu.pc = function;
    s.core0.cpu.r[1] = 1;
    s.core0.set_wfi_sleeping(false);
    s.run_until(Tick(s.current_tick.0 + 10_000));
    assert!(s.halt_reason().unwrap().contains("needs the boot ROM"));
}

#[test]
fn saved_states_keep_bootsel_mode() {
    let mut s = in_bootsel_mode(1);
    let mut restored = Rp2040System::new();
    restored.restore_state(&s.save_state().unwrap()).unwrap();
    assert_eq!(restored.boot_drive(), Some("RPI-RP2"));
    for s in [&mut s, &mut restored] {
        s.copy_to_boot_drive(&program(2)).unwrap();
    }
    // The reset is the same when it happens in a single step.
    let end = s.current_tick.0 + 10_000;
    s.run_until(Tick(end));
    while restored.current_tick.0 < end {
        restored.step_one();
    }
    assert_eq!(mark(&s), 3);
    assert!(s.save_state().unwrap() == restored.save_state().unwrap());
}
