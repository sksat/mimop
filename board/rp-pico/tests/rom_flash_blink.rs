use essiun_core::time::Tick;
use essiun_rp_pico::PicoSystem;
use essiun_rp2040::bootrom::{BootMode, BootRom};
use essiun_testkit::firmware::{build_pico_sdk_rp2040, elf_to_uf2};

fn transitions(mut board: PicoSystem) -> Vec<(u64, bool)> {
    let mut result = Vec::new();
    let mut level = board.led_on();
    while board.soc().current_tick.0 < 5_000_000 && result.is_empty() {
        board.step_one();
        assert!(!board.is_halted(), "{}", board.soc().debug_summary());
        if board.led_on() != level {
            level = board.led_on();
            result.push((board.soc().current_tick.0, level));
        }
    }
    assert_eq!(result.len(), 1, "first LED edge not reached");
    while result.len() < 5 {
        let last = result.last().unwrap().0;
        board.run_until(Tick(last + 30_000_000));
        assert_eq!(
            board.led_on(),
            level,
            "LED changed before expected blink interval"
        );
        while board.soc().current_tick.0 < last + 33_000_000 {
            board.step_one();
            assert!(!board.is_halted(), "{}", board.soc().debug_summary());
            if board.led_on() != level {
                level = board.led_on();
                result.push((board.soc().current_tick.0, level));
                break;
            }
        }
        assert!(result.last().unwrap().0 > last, "next LED edge not reached");
    }
    // The first sleep starts during runtime initialization and can straddle a timer microsecond boundary.
    result.into_iter().skip(1).collect()
}

#[test]
fn stock_sdk_blink_uf2_matches_direct_elf_with_real_rom() {
    let Some(path) = essiun_testkit::bootrom::supplied_rp2040_rom() else {
        return;
    };
    let Some(fw) = build_pico_sdk_rp2040(env!("CARGO_MANIFEST_DIR")) else {
        return;
    };
    let uf2 = elf_to_uf2(&fw.blink).unwrap();
    let rom = BootRom::new(std::fs::read(path).unwrap()).unwrap();
    let mut flash = PicoSystem::with_boot_mode(BootMode::RomFlash(rom.clone())).unwrap();
    for block in uf2.chunks_exact(512) {
        assert_eq!(
            u32::from_le_bytes(block[28..32].try_into().unwrap()),
            0xe48b_ff56
        );
        assert_eq!(u32::from_le_bytes(block[16..20].try_into().unwrap()), 256);
        let address = u32::from_le_bytes(block[12..16].try_into().unwrap());
        flash
            .soc_mut()
            .load_flash_bytes(address, &block[32..288])
            .unwrap();
    }
    let mut direct = PicoSystem::new();
    // The pico-sdk runtime resolves memcpy/memset and soft-float helpers through the ROM
    // function table, which the DirectElf HLE ROM does not provide for RP2040; mapping the real
    // ROM keeps DirectElf's boot path (no ROM reset code, no boot2) while making it runnable.
    direct.soc_mut().bus.rom_mut().load(0, rom.bytes());
    direct.load_elf(&fw.blink).unwrap();
    let via_rom = transitions(flash);
    let via_direct = transitions(direct);
    assert_eq!(
        via_rom.iter().map(|(_, level)| level).collect::<Vec<_>>(),
        via_direct
            .iter()
            .map(|(_, level)| level)
            .collect::<Vec<_>>()
    );
    let offset = via_rom[0].0 - via_direct[0].0;
    assert!(offset > 0);
    for (rom_edge, direct_edge) in via_rom.iter().zip(&via_direct) {
        assert_eq!(rom_edge.0 - direct_edge.0, offset);
    }
}
