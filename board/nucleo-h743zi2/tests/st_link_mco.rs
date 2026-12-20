use essiun_core::{board::BoardSystem, state::SaveState};
use essiun_nucleo_h743zi2::NucleoH743zi2System as Board;

const CR: u32 = 0x5802_4400;
const CFGR: u32 = CR + 16;
const HSE: u32 = 2;
const HSI: u32 = 0;

fn check_clock(board: &mut Board, enabled: bool) {
    let soc = board.soc_mut();
    let cr = soc.cpu_read32(CR).unwrap();
    soc.cpu_write32(CR, cr | (1 << 18) | (1 << 16)).unwrap();
    assert_eq!(soc.cpu_read32(CR).unwrap() & (1 << 17) != 0, enabled);
    soc.cpu_write32(CFGR, HSE).unwrap();
    assert_eq!(
        soc.cpu_read32(CFGR).unwrap() >> 3 & 7,
        if enabled { HSE } else { HSI }
    );
    if enabled {
        assert_eq!(board.sys_clk_hz(), 8_000_000);
    }
}

#[test]
fn restore_adopts_mco() {
    for enabled in [false, true] {
        let saved = Board::with_st_link_mco(enabled).save_state().unwrap();
        let mut board = if enabled {
            Board::with_st_link_mco(false)
        } else {
            Board::new()
        };
        board.restore_state(&saved).unwrap();
        check_clock(&mut board, enabled);
    }
}

#[test]
fn load_and_reset_preserve_mco() {
    let Some(elf) = essiun_testkit::firmware::build_h743_asm(env!("CARGO_MANIFEST_DIR"), "hello")
    else {
        return;
    };
    for enabled in [false, true] {
        let mut board = Board::with_st_link_mco(enabled);
        board.load_elf(&elf).unwrap();
        check_clock(&mut board, enabled);
        board.soc_mut().reset().unwrap();
        check_clock(&mut board, enabled);
    }
}

#[test]
fn reject_non_mco_frequency() {
    let mut source = Board::new();
    *source.soc_mut() =
        essiun_stm32h743::system::Stm32h743System::with_oscillators(Some(12_000_000), true, 32_768);
    let mut board = Board::new();
    assert!(board.restore_state(&source.save_state().unwrap()).is_err());
    check_clock(&mut board, true);
}
