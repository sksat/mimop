#[path = "f446_support/mod.rs"]
mod support;
use mimop_core::{state::SaveState, time::Tick};
use mimop_stm32f4::{f446::Stm32f446System as System, gpio::PortId, memory_map::USART2_BASE};
use support::{machine, pll_r_poll};

fn continue_from(mut original: System, end: u64) -> (System, System) {
    let bytes = original.save_state().unwrap();
    let mut restored = System::new(None);
    restored.restore_state(&bytes).unwrap();
    assert!(restored.save_state().unwrap() == bytes);
    while original.current_tick().0 < end {
        assert!(original.step_one(), "{:?}", original.halt_reason());
    }
    restored.run_until(Tick(end));
    assert_eq!(original.snapshot(), restored.snapshot());
    assert_eq!(original.cpu(), restored.cpu());
    assert!(original.save_state().unwrap() == restored.save_state().unwrap());
    (original, restored)
}

#[test]
fn irq96_active_and_pending_during_tx() {
    let mut s = pll_r_poll();
    s.run_until(Tick(100));
    assert_eq!(s.sys_clk_hz(), 180_000_000);
    s.cpu_write32(USART2_BASE + 4, 0x55).unwrap();
    s.run_until(Tick(300));
    s.cpu_write32(0xe000_e20c, 1).unwrap();
    assert!(s.step_one());
    s.cpu_write32(0xe000_e20c, 1).unwrap();
    let scs = s.snapshot().scs;
    assert_eq!(scs.nvic_active[3], 1);
    assert_eq!(scs.nvic_pending[3], 1);
    let (mut a, mut b) = continue_from(s, 20000);
    assert_eq!(b.cpu().r[4], 2);
    assert_eq!(b.sys_clk_hz(), 180_000_000);
    let frames = b.bus_mut().take_tx_on_pin(PortId::A, 2);
    assert_eq!(frames, a.bus_mut().take_tx_on_pin(PortId::A, 2));
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].data, 0x55);
}

#[test]
fn wfi_systick_and_fpu_continue_across_wrap() {
    for split in [1, 7, 8, 9] {
        let mut s = machine(&[0xbf30, 0x2001, 0xe7fe]);
        s.cpu_write32(0xe000_e014, 7).unwrap();
        s.cpu_write32(0xe000_e010, 7).unwrap();
        s.cpu_mut().s[0] = 0x7fc0_1234;
        s.cpu_mut().fpscr = 0x8000_0000;
        s.run_until(Tick(split));
        let (_, restored) = continue_from(s, 50);
        assert_eq!(restored.cpu().r[0], 1);
    }
}
