//! BOOTSEL mode without a mask ROM image (RP2350 §§5.2 and 5.5).
use mimop::{state::SaveState, time::Tick};
use mimop_rp_common::usb::uf2::{self, PAGE};
use mimop_rp2350::system::{Arch, Rp2350System};

const ABSOLUTE: u32 = 0xe48b_ff57;
const DATA: u32 = 0xe48b_ff58;
const ARM: u32 = 0xe48b_ff59;
const RISCV: u32 = 0xe48b_ff5a;
const FLASH: u32 = 0x1000_0000;
const RAM: u32 = 0x2000_2000;
const MARK: u32 = 0x2000_1000;

fn page(words: &[u32]) -> [u8; PAGE] {
    let mut page = [0xa5; PAGE];
    let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    page[..bytes.len()].copy_from_slice(&bytes);
    page
}
/// An image that stores `value` at `MARK` and sleeps.
fn arm(base: u32, value: u8) -> [u8; PAGE] {
    // ldr r0, =MARK; movs r1, #value; str r1, [r0]; 1: wfi; b 1b; nop
    let store = 0x2100_4802 | u32::from(value) << 16;
    arm_image(base, &[store, 0xbf30_6001, 0xbf00_e7fd, MARK])
}
fn arm_image(base: u32, code: &[u32]) -> [u8; PAGE] {
    let head = [
        0x2008_2000,
        base + 33,
        // PICOBIN block: IMAGE_TYPE, last item, link to itself.
        0xffff_ded3,
        0x1021_0142,
        0x0000_01ff,
        0,
        0xab12_3579,
        0,
    ];
    page(&[&head, code].concat())
}
fn riscv(base: u32, value: u8) -> [u8; PAGE] {
    page(&[
        0xffff_ded3,
        0x1101_0142,
        // ENTRY_POINT
        0x0000_0344,
        base + 32,
        0x2008_2000,
        0x0000_04ff,
        0,
        0xab12_3579,
        // lui t0, MARK; li t1, value; sw t1, 0(t0); 1: wfi; j 1b
        0x2000_12b7,
        u32::from(value) << 20 | 0x313,
        0x0062_a023,
        0x1050_0073,
        0xffdf_f06f,
    ])
}
fn program(value: u8) -> Vec<u8> {
    uf2::write(ARM, &[(FLASH, &arm(FLASH, value))])
}
fn advance(s: &mut Rp2350System) {
    s.run_until(Tick(s.current_tick.0 + 20_000));
    assert!(!s.is_halted(), "{}", s.debug_summary());
}
fn mark(s: &Rp2350System) -> u32 {
    s.bus.sram().read32(MARK).unwrap()
}
fn press(s: &mut Rp2350System) {
    s.set_bootsel(true);
    s.run_pin_reset();
    s.set_bootsel(false);
    advance(s);
    assert_eq!(s.boot_drive(), Some("RP2350"));
}
fn in_bootsel_mode(value: u8) -> Rp2350System {
    let mut s = Rp2350System::new();
    s.load_uf2(&program(value)).unwrap();
    advance(&mut s);
    assert_eq!(mark(&s), u32::from(value));
    assert_eq!(s.boot_drive(), None);
    press(&mut s);
    s
}

#[test]
fn a_uf2_file_replaces_the_program() {
    let mut s = in_bootsel_mode(1);
    // The boot ROM erases the SRAM.
    assert_eq!(mark(&s), 0);
    let time = s.current_tick;
    s.copy_to_boot_drive(&program(2)).unwrap();
    assert_eq!(s.boot_drive(), None);
    advance(&mut s);
    assert_eq!(mark(&s), 2);
    assert!(s.current_tick > time);
    assert!(s.copy_to_boot_drive(&program(4)).is_err());
    s.run_pin_reset();
    advance(&mut s);
    assert_eq!(s.boot_drive(), None);
}

#[test]
fn a_file_with_data_keeps_the_program() {
    for family in [ABSOLUTE, DATA] {
        let mut s = in_bootsel_mode(1);
        let data = [0x5a; PAGE];
        s.copy_to_boot_drive(&uf2::write(family, &[(FLASH + 0x1_0100, &data)]))
            .unwrap();
        advance(&mut s);
        assert_eq!(mark(&s), 1);
        let flash = s.bus.xip().as_slice();
        assert!(flash[0x1_0000..0x1_0100].iter().all(|&b| b == 0xff));
        assert_eq!(flash[0x1_0100..0x1_0200], data);
    }
}

#[test]
fn a_partition_table_needs_the_boot_rom() {
    let mut s = in_bootsel_mode(1);
    let table = page(&[0xffff_ded3, 0x0000_020a, 0, 0x0000_02ff, 0, 0xab12_3579]);
    s.copy_to_boot_drive(&uf2::write(ABSOLUTE, &[(FLASH, &table)]))
        .unwrap();
    advance(&mut s);
    assert_eq!(s.boot_drive(), Some("RP2350"));
    let error = s.copy_to_boot_drive(&program(2)).unwrap_err();
    assert!(error.contains("partition table"), "{error}");
    assert_eq!(s.bus.xip().as_slice()[..PAGE], table);
    s.copy_to_boot_drive(&uf2::write(ABSOLUTE, &[(FLASH, &arm(FLASH, 2))]))
        .unwrap();
    advance(&mut s);
    assert_eq!(mark(&s), 2);
}

#[test]
fn a_file_for_ram_starts_the_image_in_it() {
    for (family, image, arch) in [
        (ARM, arm(RAM, 4), Arch::Arm),
        (RISCV, riscv(RAM, 4), Arch::RiscV),
    ] {
        let file = uf2::write(family, &[(RAM + 0x100, &[0; PAGE]), (RAM, &image)]);
        let mut s = in_bootsel_mode(1);
        s.copy_to_boot_drive(&file).unwrap();
        advance(&mut s);
        assert_eq!(mark(&s), 4);
        assert_eq!(s.arch_sel().core0, arch);
        // The flash still has its program.
        s.run_pin_reset();
        advance(&mut s);
        assert_eq!((mark(&s), s.arch_sel().core0), (1, Arch::Arm));

        let mut s = Rp2350System::new();
        s.load_uf2(&file).unwrap();
        advance(&mut s);
        assert_eq!((mark(&s), s.arch_sel().core0), (4, arch));
    }
    // Without an image the chip stays in BOOTSEL mode.
    let mut s = in_bootsel_mode(1);
    s.copy_to_boot_drive(&uf2::write(ARM, &[(RAM, &[0; PAGE])]))
        .unwrap();
    advance(&mut s);
    assert_eq!(s.boot_drive(), Some("RP2350"));
}

#[test]
fn a_riscv_program_starts_the_riscv_cores() {
    let file = uf2::write(RISCV, &[(FLASH, &riscv(FLASH, 3))]);
    let mut s = in_bootsel_mode(1);
    s.copy_to_boot_drive(&file).unwrap();
    advance(&mut s);
    assert_eq!((mark(&s), s.arch_sel().core0), (3, Arch::RiscV));
    press(&mut s);
    s.copy_to_boot_drive(&program(2)).unwrap();
    advance(&mut s);
    assert_eq!((mark(&s), s.arch_sel().core0), (2, Arch::Arm));

    let mut s = Rp2350System::new();
    s.load_uf2(&file).unwrap();
    advance(&mut s);
    assert_eq!((mark(&s), s.arch_sel().core0), (3, Arch::RiscV));
}

#[test]
fn unusable_files_change_nothing() {
    let mut s = in_bootsel_mode(1);
    let before = s.save_state().unwrap();
    let other = uf2::write(0xe48b_ff56, &[(FLASH, &[1; PAGE])]);
    for (file, message) in [
        (&other[..], "is for another chip, not for the RP2350"),
        (b"\x7fELF", "not a UF2 file"),
    ] {
        let error = s.copy_to_boot_drive(file).unwrap_err();
        assert!(error.contains(message), "{error}");
        assert!(s.save_state().unwrap() == before);
    }
    let data = uf2::write(DATA, &[(FLASH, &[1; PAGE])]);
    let error = Rp2350System::new().load_uf2(&data).unwrap_err();
    assert!(error.contains("no IMAGE_DEF"), "{error}");
}

#[test]
fn a_chip_without_a_program_starts_in_bootsel_mode() {
    let mut s = Rp2350System::new();
    s.run_pin_reset();
    advance(&mut s);
    assert_eq!(s.boot_drive(), Some("RP2350"));
    s.copy_to_boot_drive(&program(1)).unwrap();
    advance(&mut s);
    assert_eq!(mark(&s), 1);
}

/// `reboot()` of §5.4.8.24.
#[test]
fn firmware_enters_bootsel_mode() {
    const BOOTSEL: u32 = 2;
    const NO_RETURN: u32 = 0x100;
    for disable in [0, 1] {
        let code = [
            0x8824_2416,           // movs r4, #0x16; ldrh r4, [r4]
            0x2104_4804,           // ldr r0, ="RB"; movs r1, #4 (Arm Secure)
            0x4604_47a0,           // blx r4; mov r4, r0
            0x2101_4803,           // ldr r0, =flags; movs r1, #1 (ms)
            0x2300_2200 | disable, // movs r2, #disable; movs r3, #0
            0xbf00_47a0,           // blx r4
            u32::from(u16::from_le_bytes(*b"RB")),
            BOOTSEL | NO_RETURN,
        ];
        let mut s = Rp2350System::new();
        s.load_uf2(&uf2::write(ARM, &[(FLASH, &arm_image(FLASH, &code))]))
            .unwrap();
        s.run_until(Tick(s.current_tick.0 + 1_000_000));
        if disable == 0 {
            assert_eq!(s.boot_drive(), Some("RP2350"), "{}", s.debug_summary());
            s.copy_to_boot_drive(&program(2)).unwrap();
            advance(&mut s);
            assert_eq!(mark(&s), 2);
        } else {
            let reason = s.halt_reason().unwrap();
            assert!(reason.contains("needs the boot ROM"), "{reason}");
        }
    }
}

#[test]
fn saved_states_keep_bootsel_mode() {
    for file in [program(2), uf2::write(RISCV, &[(FLASH, &riscv(FLASH, 2))])] {
        let mut s = in_bootsel_mode(1);
        s.copy_to_boot_drive(&file).unwrap();
        advance(&mut s);
        press(&mut s);
        let mut restored = Rp2350System::new();
        restored.restore_state(&s.save_state().unwrap()).unwrap();
        assert_eq!(restored.boot_drive(), Some("RP2350"));
        for s in [&mut s, &mut restored] {
            s.copy_to_boot_drive(&program(3)).unwrap();
        }
        let end = s.current_tick.0 + 20_000;
        s.run_until(Tick(end));
        while restored.current_tick.0 < end {
            restored.step_one();
        }
        assert_eq!(mark(&s), 3);
        assert!(s.save_state().unwrap() == restored.save_state().unwrap());
    }
}
