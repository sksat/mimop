use mimop_core::board::BoardSystem;
use mimop_core::time::Tick;
use mimop_rp_common::errata::{Package, Rp2350Stepping, Stepping};
use mimop_rp2350::bootrom::{BootMode, BootRom};
use mimop_rp2350::errata::{ChipVariant, ErrataConfig};
use mimop_testkit::firmware::{PICO_SDK_HELLO_SERIAL_LINE, build_pico_sdk_rp2350};
use mimop_xiao_rp2350::XiaoRp2350System;

fn board_with_rom(rom: BootRom) -> XiaoRp2350System {
    let stepping = match rom.version() {
        2 => Rp2350Stepping::A2,
        3 => Rp2350Stepping::A3,
        4 => Rp2350Stepping::A4,
        _ => panic!("unsupported ROM version"),
    };
    let variant = ChipVariant::new(Stepping::Rp2350(stepping), Package::Qfn60).unwrap();
    let mut board = XiaoRp2350System::with_errata(ErrataConfig::new(variant)).unwrap();
    board.system.set_boot_mode(BootMode::RomFlash(rom)).unwrap();
    board
}

fn synthetic_board(elf: &[u8]) -> XiaoRp2350System {
    let mut bytes = mimop_rp2350::bootrom::ROM_IMAGE.to_vec();
    bytes[..4].copy_from_slice(&0x2008_2000u32.to_le_bytes());
    bytes[4..8].copy_from_slice(&0x601u32.to_le_bytes());
    bytes[0x600..0x602].copy_from_slice(&0xe7feu16.to_le_bytes());
    let mut board =
        XiaoRp2350System::with_boot_mode(BootMode::RomFlash(BootRom::new(bytes).unwrap())).unwrap();
    board.load_elf(elf).unwrap();
    board.system.start_rom_flash_app_for_test().unwrap();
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
    let initial = board.led_user_on();
    let first_edge = (1..=41)
        .find(|million| {
            board.run_until(Tick(million * 1_000_000));
            assert!(!board.is_halted(), "{:?}", board.halt_reason());
            board.led_user_on() != initial
        })
        .expect("first LED edge");
    let second_edge = (first_edge + 1..=first_edge + 40).find(|million| {
        board.run_until(Tick(million * 1_000_000));
        assert!(!board.is_halted(), "{:?}", board.halt_reason());
        board.led_user_on() == initial
    });
    assert!(second_edge.is_some(), "second LED edge");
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
    let mut direct = XiaoRp2350System::new();
    direct.load_elf(&fw.hello_serial).unwrap();
    flash.run_until(Tick(2_000_000));
    direct.run_until(Tick(2_000_000));
    assert!(!flash.is_halted(), "{:?}", flash.halt_reason());
    assert!(!direct.is_halted(), "{:?}", direct.halt_reason());
    assert_eq!(flash.drain_uart_tx(0), PICO_SDK_HELLO_SERIAL_LINE);
    assert_eq!(direct.drain_uart_tx(0), PICO_SDK_HELLO_SERIAL_LINE);
}

fn blink_edges(mut board: XiaoRp2350System) -> Vec<(u64, bool)> {
    board.run_until(Tick(2_000_000));
    assert!(!board.is_halted(), "{:?}", board.halt_reason());
    assert_ne!(board.gpio_output_state().output_enable & (1 << 25), 0);
    let mut edges = Vec::new();
    let mut level = board.led_user_on();
    while edges.len() < 4 {
        let deadline = edges
            .last()
            .map_or(41_000_000, |(tick, _)| tick + 39_000_000);
        if let Some((tick, _)) = edges.last() {
            board.run_until(Tick(tick + 35_000_000));
            assert!(!board.is_halted(), "{:?}", board.halt_reason());
            assert_eq!(board.led_user_on(), level);
        }
        while board.current_tick().0 < deadline {
            assert!(board.step_one(), "{:?}", board.halt_reason());
            if board.led_user_on() != level {
                level = board.led_user_on();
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
    let mut flash = board_with_rom(rom);
    flash.load_elf(&fw.blink).unwrap();
    let mut direct = XiaoRp2350System::new();
    direct.load_elf(&fw.blink).unwrap();
    let via_rom = blink_edges(flash);
    let via_direct = blink_edges(direct);
    let offset = via_rom[0].0 - via_direct[0].0;
    assert!(offset > 0);
    for (rom, direct) in via_rom.iter().zip(&via_direct) {
        assert_eq!(rom.1, direct.1);
        // The ROM and DirectElf start TIMER0 at different phases; sleep
        // deadlines can differ by at most one modelled timer microsecond.
        assert!(
            (rom.0 - direct.0).abs_diff(offset) <= 150,
            "ROM {via_rom:?}, DirectElf {via_direct:?}"
        );
    }
}

use mimop_core::board::BoardSignals as _;
