use mimop_core::board::BoardSystem;
use mimop_core::state::SaveState;
use mimop_core::time::Tick;
use mimop_pico2::Pico2System;
use mimop_rp_common::errata::{Package, Rp2350Stepping, Stepping};
use mimop_rp2350::bootrom::{BootMode, BootRom};
use mimop_rp2350::errata::{ChipVariant, ErrataConfig};
use mimop_rp2350::qmi::ReadPath;
use mimop_testkit::firmware::{PICO_SDK_HELLO_SERIAL_LINE, build_pico_sdk_rp2350};

fn synthetic_rom() -> BootRom {
    let mut bytes = mimop_rp2350::bootrom::ROM_IMAGE.to_vec();
    bytes[..4].copy_from_slice(&0x2008_2000u32.to_le_bytes());
    bytes[4..8].copy_from_slice(&0x601u32.to_le_bytes());
    bytes[0x600..0x602].copy_from_slice(&0xe7feu16.to_le_bytes());
    BootRom::new(bytes).unwrap()
}

fn synthetic_board(elf: &[u8]) -> Pico2System {
    let mut board = Pico2System::with_boot_mode(BootMode::RomFlash(synthetic_rom())).unwrap();
    board.load_elf(elf).unwrap();
    board.system.start_rom_flash_app_for_test().unwrap();
    board
}

fn board_with_rom(rom: BootRom) -> Pico2System {
    let stepping = match rom.version() {
        2 => Rp2350Stepping::A2,
        3 => Rp2350Stepping::A3,
        4 => Rp2350Stepping::A4,
        _ => panic!("unsupported ROM version"),
    };
    let variant = ChipVariant::new(Stepping::Rp2350(stepping), Package::Qfn60).unwrap();
    let mut board = Pico2System::with_errata(ErrataConfig::new(variant)).unwrap();
    board.system.set_boot_mode(BootMode::RomFlash(rom)).unwrap();
    board
}

#[test]
fn synthetic_rom_hello_serial_runs_from_flash() {
    let Some(fw) = build_pico_sdk_rp2350(env!("CARGO_MANIFEST_DIR")) else {
        return;
    };
    let mut board = synthetic_board(&fw.hello_serial);
    board.run_until(Tick(2_000_000));
    assert!(!board.is_halted(), "{:?}", board.halt_reason());
    assert_eq!(board.drain_uart_tx(0), PICO_SDK_HELLO_SERIAL_LINE);
}

#[test]
fn synthetic_rom_blink_has_led_edges() {
    let Some(fw) = build_pico_sdk_rp2350(env!("CARGO_MANIFEST_DIR")) else {
        return;
    };
    let mut board = synthetic_board(&fw.blink);
    let first = board.led_on();
    board.run_until(Tick(5_000_000));
    assert!(!board.is_halted(), "{:?}", board.halt_reason());
    assert_ne!(board.led_on(), first);
    board.run_until(Tick(40_000_000));
    assert!(!board.is_halted(), "{:?}", board.halt_reason());
    assert_eq!(board.led_on(), first);
}

#[test]
fn synthetic_rom_flash_batch_matches_step_and_odd_chunks() {
    let Some(fw) = build_pico_sdk_rp2350(env!("CARGO_MANIFEST_DIR")) else {
        return;
    };
    let mut stepped = synthetic_board(&fw.hello_serial);
    let mut batch = synthetic_board(&fw.hello_serial);
    let mut chunks = synthetic_board(&fw.hello_serial);
    let end = 100_000;
    for _ in 0..end {
        assert!(stepped.step_one(), "{:?}", stepped.halt_reason());
    }
    batch.run_until(Tick(end));
    for tick in (777..end).step_by(777) {
        chunks.run_until(Tick(tick));
    }
    chunks.run_until(Tick(end));
    assert!(!batch.is_halted(), "{:?}", batch.halt_reason());
    assert!(!chunks.is_halted(), "{:?}", chunks.halt_reason());
    assert_eq!(stepped.save_state().unwrap(), batch.save_state().unwrap());
    assert_eq!(stepped.save_state().unwrap(), chunks.save_state().unwrap());
}

#[test]
fn synthetic_rom_reset_mmio_fast_paths_match_step_one() {
    let Some(fw) = build_pico_sdk_rp2350(env!("CARGO_MANIFEST_DIR")) else {
        return;
    };
    for (address, value) in [(0x4001_8004u32, 1u32 << 24), (0xe000_ed0c, 0x05fa_0004)] {
        let mut stepped = synthetic_board(&fw.hello_serial);
        let mut batched = synthetic_board(&fw.hello_serial);
        for board in [&mut stepped, &mut batched] {
            let base = 0x2000_0100;
            for (offset, instruction) in [(0, 0x4801u16), (2, 0x4902), (4, 0x6001), (6, 0xe7fe)] {
                board
                    .system
                    .bus
                    .sram_mut()
                    .load(base + offset, &instruction.to_le_bytes());
            }
            board
                .system
                .bus
                .sram_mut()
                .load(base + 8, &address.to_le_bytes());
            board
                .system
                .bus
                .sram_mut()
                .load(base + 12, &value.to_le_bytes());
            let mimop_rp2350::system::CpuCore::Arm(core) = &mut board.system.core0 else {
                panic!()
            };
            core.reg.set_pc(base);
        }
        for _ in 0..1_000 {
            assert!(stepped.step_one(), "{:?}", stepped.halt_reason());
        }
        batched.run_until(Tick(1_000));
        assert!(!batched.is_halted(), "{:?}", batched.halt_reason());
        assert_eq!(
            stepped.save_state().unwrap(),
            batched.save_state().unwrap(),
            "MMIO {address:#x}"
        );
    }
}

#[test]
fn real_rom_app_entry_state_matches_test_handoff() {
    let Some(path) = mimop_testkit::bootrom::supplied_rp2350_rom() else {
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
        _ => panic!("unknown ROM"),
    };
    let variant = ChipVariant::new(Stepping::Rp2350(stepping), Package::Qfn60).unwrap();
    let mut board = Pico2System::with_errata(ErrataConfig::new(variant)).unwrap();
    board.system.set_boot_mode(BootMode::RomFlash(rom)).unwrap();
    board.load_elf(&fw.hello_serial).unwrap();
    let target = mimop_rp2350::image_def::boot_target(board.system.bus.xip().as_slice()).unwrap();
    for _ in 0..100_000 {
        if let mimop_rp2350::system::CpuCore::Arm(core) = &board.system.core0
            && core.reg.pc() == target.pc
        {
            break;
        }
        assert!(board.step_one(), "{:?}", board.halt_reason());
    }
    let mut synthetic = synthetic_rom().bytes().to_vec();
    synthetic[0x13] = version;
    let variant = ChipVariant::new(Stepping::Rp2350(stepping), Package::Qfn60).unwrap();
    let mut handoff = Pico2System::with_errata(ErrataConfig::new(variant)).unwrap();
    handoff
        .system
        .set_boot_mode(BootMode::RomFlash(BootRom::new(synthetic).unwrap()))
        .unwrap();
    handoff.load_elf(&fw.hello_serial).unwrap();
    handoff.system.start_rom_flash_app_for_test().unwrap();
    let offsets = [0, 0xc, 0x10, 0x14, 0x18, 0x1c, 0x20, 0x24, 0x28, 0x2c, 0x30];
    let qmi_state = |board: &mut Pico2System| {
        let q = board.system.periph.qmi.as_mut().unwrap();
        (
            offsets.map(|off| q.read(off)),
            q.flash.continuous_read(),
            q.flash.continuous_lanes(),
            q.flash.quad_enabled(),
            q.read_path(),
        )
    };
    assert_eq!(qmi_state(&mut board), qmi_state(&mut handoff));
    let core_state = |board: &mut Pico2System| {
        let mimop_rp2350::system::CpuCore::Arm(core) = &board.system.core0 else {
            panic!()
        };
        (
            core.reg.pc(),
            core.reg.sp_main(),
            core.reg.mode(),
            core.coproc.security.clone(),
            board.system.scs0.read(0xd08),
        )
    };
    assert_eq!(core_state(&mut board), core_state(&mut handoff));
    assert_eq!(
        board.system.periph.sysctrl.rom.accessctrl,
        handoff.system.periph.sysctrl.rom.accessctrl
    );
    assert_eq!(
        board.system.periph.sysctrl.rom.powman,
        handoff.system.periph.sysctrl.rom.powman
    );
    assert_eq!(
        board.system.periph.sysctrl.clocks,
        handoff.system.periph.sysctrl.clocks
    );
}

#[test]
fn stock_sdk_hello_serial_matches_direct_elf_after_real_rom() {
    let Some(path) = mimop_testkit::bootrom::supplied_rp2350_rom() else {
        return;
    };
    let Some(fw) = build_pico_sdk_rp2350(env!("CARGO_MANIFEST_DIR")) else {
        return;
    };
    let rom = BootRom::new(std::fs::read(path).unwrap()).unwrap();
    let mut flash = board_with_rom(rom);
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
    let Some(path) = mimop_testkit::bootrom::supplied_rp2350_rom() else {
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
    let Some(path) = mimop_testkit::bootrom::supplied_rp2350_rom() else {
        return;
    };
    let Some(fw) = build_pico_sdk_rp2350(env!("CARGO_MANIFEST_DIR")) else {
        return;
    };
    let rom = BootRom::new(std::fs::read(path).unwrap()).unwrap();
    let mut original = board_with_rom(rom.clone());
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
        let mut restored = board_with_rom(rom.clone());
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
    let Some(path) = mimop_testkit::bootrom::supplied_rp2350_rom() else {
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
    let Some(path) = mimop_testkit::bootrom::supplied_rp2350_rom() else {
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

use mimop_core::board::BoardSignals as _;
