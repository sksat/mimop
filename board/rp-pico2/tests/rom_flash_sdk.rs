use essiun_core::board::BoardSystem;
use essiun_core::state::SaveState;
use essiun_core::time::Tick;
use essiun_rp_common::errata::{Package, Rp2350Stepping, Stepping};
use essiun_rp_pico2::Pico2System;
use essiun_rp2350::bootrom::{BootMode, BootRom};
use essiun_rp2350::errata::{ChipVariant, ErrataConfig};
use essiun_rp2350::qmi::ReadPath;
use essiun_testkit::firmware::{PICO_SDK_HELLO_SERIAL_LINE, build_pico_sdk_rp2350};

#[test]
fn stock_sdk_hello_serial_matches_direct_elf_after_real_rom() {
    let Some(path) = essiun_testkit::bootrom::supplied_rp2350_rom() else {
        return;
    };
    let Some(fw) = build_pico_sdk_rp2350(env!("CARGO_MANIFEST_DIR")) else {
        return;
    };
    let rom = BootRom::new(std::fs::read(path).unwrap()).unwrap();
    let mut flash = Pico2System::with_boot_mode(BootMode::RomFlash(rom)).unwrap();
    flash.load_elf(&fw.hello_serial).unwrap();
    let mut direct = Pico2System::new();
    direct.load_elf(&fw.hello_serial).unwrap();
    flash.run_until(Tick(2_000_000));
    direct.run_until(Tick(2_000_000));
    assert!(!flash.is_halted(), "{:?}", flash.halt_reason());
    assert!(!direct.is_halted(), "{:?}", direct.halt_reason());
    assert_eq!(flash.drain_uart_tx(0), PICO_SDK_HELLO_SERIAL_LINE);
    assert_eq!(direct.drain_uart_tx(0), PICO_SDK_HELLO_SERIAL_LINE);
}

#[test]
fn rom_launch_uses_plain_xip_for_hello_serial() {
    let Some(path) = essiun_testkit::bootrom::supplied_rp2350_rom() else {
        return;
    };
    let Some(fw) = build_pico_sdk_rp2350(env!("CARGO_MANIFEST_DIR")) else {
        return;
    };
    let rom = BootRom::new(std::fs::read(path).unwrap()).unwrap();
    let version = rom.version();
    let stepping = match version {
        2 => Rp2350Stepping::A2,
        3 => Rp2350Stepping::A3,
        4 => Rp2350Stepping::A4,
        _ => panic!("unsupported ROM version"),
    };
    let variant = ChipVariant::new(Stepping::Rp2350(stepping), Package::Qfn60).unwrap();
    let mut board = Pico2System::with_errata(ErrataConfig::new(variant)).unwrap();
    board.system.set_boot_mode(BootMode::RomFlash(rom)).unwrap();
    board.load_elf(&fw.hello_serial).unwrap();
    board.run_until(Tick(2_000_000));
    assert!(!board.is_halted(), "{:?}", board.halt_reason());
    assert_eq!(board.drain_uart_tx(0), PICO_SDK_HELLO_SERIAL_LINE);
    let qmi = board.system.periph.qmi.as_mut().unwrap();
    let fmt = qmi.read(0x10);
    let command = qmi.read(0x14);
    eprintln!("A{version} app XIP format {fmt:#x}, command {command:#x}");
    assert_eq!(
        qmi.read_path(),
        ReadPath::Plain,
        "A{version} format {fmt:#x} command {command:#x}"
    );
    assert_eq!(board.system.bus.xip().size(), qmi.flash.capacity);
}

#[test]
fn rom_flash_state_at_scan_app_and_reboot_continues_identically() {
    let Some(path) = essiun_testkit::bootrom::supplied_rp2350_rom() else {
        return;
    };
    let Some(fw) = build_pico_sdk_rp2350(env!("CARGO_MANIFEST_DIR")) else {
        return;
    };
    let rom = BootRom::new(std::fs::read(path).unwrap()).unwrap();
    let mut original = Pico2System::with_boot_mode(BootMode::RomFlash(rom.clone())).unwrap();
    original.load_elf(&fw.hello_serial).unwrap();
    for _ in 0..100_000 {
        let qmi = original.system.periph.qmi.as_ref().unwrap();
        if qmi.direct_enabled() && qmi.cs0_asserted() {
            break;
        }
        assert!(original.step_one(), "{:?}", original.halt_reason());
    }
    let qmi = original.system.periph.qmi.as_ref().unwrap();
    assert!(qmi.direct_enabled() && qmi.cs0_asserted());
    let direct_size = Pico2System::new().save_state().unwrap().len();
    let rom_size = original.save_state().unwrap().len();
    assert_eq!(
        original.fork().unwrap().save_state().unwrap(),
        original.save_state().unwrap()
    );
    eprintln!("Pico 2 state bytes: RomFlash={rom_size}, DirectElf={direct_size}");
    for milestone in 0..3 {
        if milestone == 1 {
            original.run_until(Tick(2_000_000));
        }
        if milestone == 2 {
            original.system.inject_watchdog_reset();
        }
        let saved = original.save_state().unwrap();
        let mut restored = Pico2System::with_boot_mode(BootMode::RomFlash(rom.clone())).unwrap();
        restored.restore_state(&saved).unwrap();
        assert_eq!(restored.save_state().unwrap(), saved);
        let end = Tick(original.current_tick().0 + 1000);
        original.run_until(end);
        restored.run_until(end);
        assert_eq!(
            original.save_state().unwrap(),
            restored.save_state().unwrap()
        );
        assert_eq!(original.drain_uart_tx(0), restored.drain_uart_tx(0));
    }
}

fn blink_edges(mut board: Pico2System) -> Vec<(u64, bool)> {
    let mut edges = Vec::new();
    let mut level = board.led_on();
    while edges.len() < 4 {
        let deadline = edges
            .last()
            .map_or(5_000_000, |(tick, _)| tick + 39_000_000);
        if let Some((tick, _)) = edges.last() {
            board.run_until(Tick(tick + 35_000_000));
            assert!(!board.is_halted(), "{:?}", board.halt_reason());
            assert_eq!(board.led_on(), level);
        }
        while board.current_tick().0 < deadline {
            assert!(board.step_one(), "{:?}", board.halt_reason());
            if board.led_on() != level {
                level = board.led_on();
                edges.push((board.current_tick().0, level));
                break;
            }
        }
        assert!(
            board.current_tick().0 < deadline,
            "LED edge missing before {deadline}"
        );
    }
    edges
}

#[test]
fn stock_sdk_blink_edges_match_direct_elf_after_real_rom() {
    let Some(path) = essiun_testkit::bootrom::supplied_rp2350_rom() else {
        return;
    };
    let Some(fw) = build_pico_sdk_rp2350(env!("CARGO_MANIFEST_DIR")) else {
        return;
    };
    let rom = BootRom::new(std::fs::read(path).unwrap()).unwrap();
    let version = rom.version();
    let stepping = match version {
        2 => Rp2350Stepping::A2,
        3 => Rp2350Stepping::A3,
        4 => Rp2350Stepping::A4,
        _ => panic!("unsupported ROM version"),
    };
    let variant = ChipVariant::new(Stepping::Rp2350(stepping), Package::Qfn60).unwrap();
    let mut flash = Pico2System::with_errata(ErrataConfig::new(variant)).unwrap();
    flash.system.set_boot_mode(BootMode::RomFlash(rom)).unwrap();
    flash.load_elf(&fw.blink).unwrap();
    let mut direct = Pico2System::with_errata(ErrataConfig::new(variant)).unwrap();
    direct.load_elf(&fw.blink).unwrap();
    let via_rom = blink_edges(flash);
    let via_direct = blink_edges(direct);
    let offset = via_rom[0].0 - via_direct[0].0;
    eprintln!(
        "A{version} blink first LED edge: ROM {} ticks, DirectElf {} ticks, offset {offset} ticks",
        via_rom[0].0, via_direct[0].0
    );
    assert!(offset > 0);
    for (rom, direct) in via_rom.iter().zip(&via_direct) {
        assert_eq!(rom.1, direct.1);
        // TIMER0 starts during ROM setup, so the first sleep may cross a
        // different 1 µs timer boundary than DirectElf initialization.
        assert!(
            (rom.0 - direct.0).abs_diff(offset) <= 150,
            "ROM {via_rom:?}, DirectElf {via_direct:?}"
        );
    }
}

#[test]
#[ignore = "timing measurement"]
fn measure_first_blink_edge_offset() {
    let Some(path) = essiun_testkit::bootrom::supplied_rp2350_rom() else {
        return;
    };
    let Some(fw) = build_pico_sdk_rp2350(env!("CARGO_MANIFEST_DIR")) else {
        return;
    };
    let rom = BootRom::new(std::fs::read(path).unwrap()).unwrap();
    let version = rom.version();
    let stepping = match version {
        2 => Rp2350Stepping::A2,
        3 => Rp2350Stepping::A3,
        4 => Rp2350Stepping::A4,
        _ => panic!("unsupported ROM version"),
    };
    let variant = ChipVariant::new(Stepping::Rp2350(stepping), Package::Qfn60).unwrap();
    let mut flash = Pico2System::with_errata(ErrataConfig::new(variant)).unwrap();
    flash.system.set_boot_mode(BootMode::RomFlash(rom)).unwrap();
    flash.load_elf(&fw.blink).unwrap();
    let mut direct = Pico2System::with_errata(ErrataConfig::new(variant)).unwrap();
    direct.load_elf(&fw.blink).unwrap();
    let first = |mut board: Pico2System| {
        let before = board.led_on();
        while board.current_tick().0 < 5_000_000 {
            assert!(board.step_one(), "{:?}", board.halt_reason());
            if board.led_on() != before {
                return board.current_tick().0;
            }
        }
        panic!("first LED edge absent");
    };
    let via_rom = first(flash);
    let via_direct = first(direct);
    eprintln!(
        "A{version}: first LED edge ROM={via_rom}, DirectElf={via_direct}, offset={}",
        via_rom - via_direct
    );
}
