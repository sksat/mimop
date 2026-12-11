use essiun_core::board::BoardSystem;
use essiun_core::time::Tick;
use essiun_rp2350::bootrom::{BootMode, BootRom};
use essiun_testkit::firmware::{PICO_SDK_HELLO_SERIAL_LINE, build_pico_sdk_rp2350};
use essiun_xiao_rp2350::XiaoRp2350System;

#[test]
fn stock_sdk_hello_serial_matches_direct_elf_after_real_rom() {
    let Some(path) = essiun_testkit::bootrom::supplied_rp2350_rom() else {
        return;
    };
    let Some(fw) = build_pico_sdk_rp2350(env!("CARGO_MANIFEST_DIR")) else {
        return;
    };
    let rom = BootRom::new(std::fs::read(path).unwrap()).unwrap();
    let mut flash = XiaoRp2350System::with_boot_mode(BootMode::RomFlash(rom)).unwrap();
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
    let Some(path) = essiun_testkit::bootrom::supplied_rp2350_rom() else {
        return;
    };
    let Some(fw) = build_pico_sdk_rp2350(env!("CARGO_MANIFEST_DIR")) else {
        return;
    };
    let rom = BootRom::new(std::fs::read(path).unwrap()).unwrap();
    let mut flash = XiaoRp2350System::with_boot_mode(BootMode::RomFlash(rom)).unwrap();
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
