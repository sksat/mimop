mod common;
use essiun_core::{state::SaveState, time::Tick};
use essiun_stm32l476::memory_map::*;
#[test]
fn pll_switch_and_systick() {
    // r0=RCC, r1=PLLCFGR, r2=CR, r3=SW, r4=FLASH_ACR, r5=LATENCY+cache, r6=PWR, r7=VOS.
    let mut s = common::program(&[
        0x6037, 0x6025, 0x60c1, 0x6002, 0x6801, 0x0189, 0xd5fc, 0x6083, 0xe7fe,
    ]);
    s.cpu_write32(RCC_BASE + 0x58, 1 << 28).unwrap();
    s.cpu_write32(PWR_BASE, 0x400).unwrap();
    for (i, v) in [
        RCC_BASE,
        0x01002801,
        0x01000063,
        3,
        FLASH_INTERFACE_BASE,
        0x604,
        PWR_BASE,
        0x200,
    ]
    .into_iter()
    .enumerate()
    {
        s.cpu_mut().r[i] = v;
    }
    s.bus_mut().load_flash(0x200, &[1, 0x37, 0x70, 0x47]);
    s.cpu_write32(0xe000e014, 100).unwrap();
    s.cpu_write32(0xe000e010, 7).unwrap();
    let mut b = s.fork().unwrap();
    for end in [5, 50, 101, 150, 1024] {
        while s.current_tick() < Tick(end) {
            assert!(s.step_one(), "{:?}", s.halt_reason());
        }
        b.run_until(Tick(end));
        assert!(
            s.save_state().unwrap() == b.save_state().unwrap(),
            "tick {end}"
        );
    }
    assert_eq!(b.sys_clk_hz(), 80_000_000);
    assert!(b.cpu().r[7] > 0x200);
    assert!(b.batched_ticks() > 0);
}

#[test]
fn poll_and_sleep_fast_forward_respect_deadlines() {
    // LDR, LSLS, BPL polling LSERDY before WFI.
    let mut s = common::program(&[0x6801, 0x0789, 0xd5fc, 0xbf30, 0xe7fe]);
    s.cpu_mut().r[0] = RCC_BASE + 0x90;
    s.cpu_write32(RCC_BASE + 0x90, 1).unwrap();
    s.cpu_write32(0xe000e014, 250).unwrap();
    s.cpu_write32(0xe000e010, 7).unwrap();
    let mut b = s.fork().unwrap();
    b.run_until(Tick(300));
    for _ in 0..300 {
        assert!(s.step_one());
    }
    assert!(b.poll_ff_ticks() > 0);
    assert!(b.sleep_ff_ticks() > 0);
    assert!(b.save_state().unwrap() == s.save_state().unwrap());
}
