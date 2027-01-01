use mimop::{
    assert_dsl::MemWidth, board::Board as BoardTrait, board_io::BoardInput, state::SaveState,
    time::Tick,
};
use mimop_nucleo_l476rg::NucleoL476rg as Board;
use mimop_testkit::firmware::build_l476_asm;

fn boot() -> Option<Board> {
    let elf = build_l476_asm(env!("CARGO_MANIFEST_DIR"), "adc_scan_trgo")?;
    let mut b = Board::new();
    for (ch, v) in [(1, 0.825), (2, 1.65), (3, 2.475)] {
        b.set_adc_voltage(ch, v).unwrap();
    }
    b.load_elf(&elf).unwrap();
    Some(b)
}
fn buf(b: &Board) -> [u64; 3] {
    [0, 2, 4].map(|o| b.read_memory(0x20000040 + o, MemWidth::U16).unwrap())
}
fn run_checked(b: &mut Board, end: u64) {
    b.run_until(Tick(end));
    assert!(!b.is_halted(), "{:?}", b.halt_reason());
}
fn advance(b: &mut Board, end: u64, step: bool) {
    if step {
        while b.current_tick().0 < end {
            assert!(b.step_one(), "{:?}", b.halt_reason());
        }
    } else {
        run_checked(b, end);
    }
    assert!(!b.is_halted(), "{:?}", b.halt_reason());
}

fn scenario(step: bool) -> Board {
    let mut b = boot().unwrap();
    advance(&mut b, 8211, step);
    assert_eq!(buf(&b), [0, 0, 0]);
    advance(&mut b, 8212, step);
    assert_eq!(buf(&b), [0, 0, 0]);
    advance(&mut b, 8227, step);
    assert_eq!(buf(&b), [1024, 0, 0]);
    advance(&mut b, 8242, step);
    assert_eq!(buf(&b), [1024, 2048, 0]);
    advance(&mut b, 8257, step);
    assert_eq!(buf(&b), [1024, 2048, 3071]);
    b.set_adc_voltage(2, 0.4125).unwrap();
    advance(&mut b, 8286, step);
    assert_eq!(buf(&b), [1024, 2048, 3071]);
    advance(&mut b, 8287, step);
    assert_eq!(buf(&b), [1024, 2048, 3071]);
    advance(&mut b, 8302, step);
    assert_eq!(buf(&b), [1024, 512, 3071]);
    advance(&mut b, 8332, step);
    assert_eq!(buf(&b), [1024, 512, 3071]);
    b
}

#[test]
fn firmware_adc_scan_dma_triggered_by_tim_trgo() {
    let Some(mut b) = boot() else { return };
    run_checked(&mut b, 8211);
    assert_eq!(buf(&b), [0, 0, 0]);
    run_checked(&mut b, 8212);
    assert_eq!(buf(&b), [0, 0, 0]);
    run_checked(&mut b, 8257);
    assert_eq!(buf(&b), [1024, 2048, 3071]);
    b.set_adc_voltage(2, 0.4125).unwrap();
    run_checked(&mut b, 8332);
    assert_eq!(buf(&b), [1024, 512, 3071]);
}

#[test]
fn firmware_adc_scan_step_run_and_restore_are_equivalent() {
    let Some(mut reference) = boot() else { return };
    run_checked(&mut reference, 8257);
    reference.set_adc_voltage(2, 0.4125).unwrap();
    let saved = reference.save_state().unwrap();
    let mut resumed = boot().unwrap();
    resumed.restore_state(&saved).unwrap();
    run_checked(&mut reference, 8332);
    run_checked(&mut resumed, 8332);
    assert_eq!(buf(&reference), [1024, 512, 3071]);
    assert_eq!(
        reference.save_state().unwrap(),
        resumed.save_state().unwrap()
    );
    let stepped = scenario(true);
    let batched = scenario(false);
    assert_eq!(buf(&stepped), buf(&batched));
    assert_eq!(stepped.current_tick(), batched.current_tick());
}

use mimop::board::BoardDebug as _;

// RM0351 table 46 and §24.6. Each completed window requests its own transfer.
#[test]
fn dfsdm_batched_samples_match_single_steps_after_restore() {
    let Some(elf) = build_l476_asm(env!("CARGO_MANIFEST_DIR"), "dfsdm_sleep") else {
        return;
    };
    const D: u32 = 0x40016000;
    const C: u32 = 0x40020044;
    let mut seed = 0xdeadbeefu32;
    for serial in [false, true] {
        let mut b = Board::new();
        b.load_elf(&elf).unwrap();
        for (a, v) in [
            (0x40021048, 1),
            (0x40021060, 1 << 24),
            (D, if serial { 0x80000080 } else { 0x80002080 }),
            (D + 0x114, 3),
            (D + 0x100, 0x260001),
            (C + 4, 4),
            (C + 8, D + 0x11c),
            (C + 12, 0x20000040),
            (C, 0xa81),
        ] {
            b.soc_mut().cpu_write32(a, v).unwrap();
        }
        let samples: [i16; 16] = std::array::from_fn(|_| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            if serial {
                if seed >> 31 == 0 { -1 } else { 1 }
            } else {
                (seed >> 16) as i16
            }
        });
        let feed = |board: &mut Board, x: &[i16]| {
            if serial {
                board
                    .dfsdm_serial(0, &x.iter().map(|&v| v > 0).collect::<Vec<_>>())
                    .unwrap();
            } else {
                board.dfsdm_parallel(0, x).unwrap();
            }
        };
        advance(&mut b, 8, false);
        feed(&mut b, &samples[..2]);
        let mut restored = Board::new();
        restored.restore_state(&b.save_state().unwrap()).unwrap();
        feed(&mut restored, &samples[2..]);
        for x in &samples[2..] {
            feed(&mut b, std::slice::from_ref(x));
        }
        advance(&mut restored, 20, false);
        advance(&mut b, 20, true);
        assert_eq!(restored.save_state().unwrap(), b.save_state().unwrap());
        for (i, x) in samples.as_chunks::<4>().0.iter().enumerate() {
            let expected = x.iter().copied().map(i32::from).sum::<i32>();
            assert_eq!(
                b.soc_mut().cpu_read32(0x20000040 + 4 * i as u32).unwrap(),
                (expected as u32) << 8
            );
        }
    }
}

// RM0351 §24.4, Figure 166. Eight CKOUT periods elapse while the processor sleeps.
#[test]
fn dfsdm_clock_loss_during_wfi_preserves_phase() {
    let Some(elf) = build_l476_asm(env!("CARGO_MANIFEST_DIR"), "dfsdm_sleep") else {
        return;
    };
    let mut b = Board::new();
    b.load_elf(&elf).unwrap();
    let d = 0x40016000;
    for (a, v) in [(0x40021060, 1 << 24), (d, 0x800300c0), (d + 0x104, 64)] {
        b.soc_mut().cpu_write32(a, v).unwrap();
    }
    b.dfsdm_pins(0, false, true).unwrap();
    b.dfsdm_pins(0, true, true).unwrap();
    b.soc_mut().cpu_write32(d + 0x10c, 65536).unwrap();
    advance(&mut b, 12, false);
    let mut restored = Board::new();
    restored.restore_state(&b.save_state().unwrap()).unwrap();
    for (board, step) in [(&mut b, true), (&mut restored, false)] {
        advance(board, 31, step);
        assert_eq!(board.soc_mut().cpu_read32(d + 0x108).unwrap() & 65536, 0);
        advance(board, 32, step);
        assert_ne!(board.soc_mut().cpu_read32(d + 0x108).unwrap() & 65536, 0);
    }
    assert_eq!(restored.save_state().unwrap(), b.save_state().unwrap());
}
