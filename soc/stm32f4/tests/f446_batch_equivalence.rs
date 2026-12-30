#[path = "f446_support/mod.rs"]
mod support;
use mimop_core::{state::SaveState, time::Tick};
use mimop_stm32f4::{f446::Stm32f446System as System, gpio::PortId, memory_map::*};
use support::{machine, pll_r_poll};

fn compare(a: &mut System, b: &mut System, splits: &[u64]) {
    for &end in splits {
        while a.current_tick().0 < end {
            assert!(a.step_one(), "{:?}", a.halt_reason());
        }
        b.run_until(Tick(end));
        assert_eq!(a.snapshot(), b.snapshot(), "tick {end}");
        assert_eq!(a.cpu(), b.cpu());
        assert_eq!(a.executed_instructions(), b.executed_instructions());
    }
    // Fast-forwarding can leave lazy counters based at an earlier tick.
    for addr in [0xe000_e018, TIM2_BASE + 0x24] {
        assert_eq!(a.cpu_read32(addr), b.cpu_read32(addr));
    }
    assert!(a.save_state().unwrap() == b.save_state().unwrap());
}

#[test]
fn busy_loop() {
    compare(
        &mut machine(&[0xe7fe]),
        &mut machine(&[0xe7fe]),
        &[1, 37, 10000],
    );
}

#[test]
fn systick_wrap_interrupts_polling() {
    for address in [0xe000_e010, 0xe000_e018, 0xe000_e01c, 0xe000_e10c] {
        let make = || {
            let mut s = machine(&[0x6808, 0xe7fd]);
            s.cpu_mut().r[1] = address;
            s.cpu_write32(0xe000_e014, 4095).unwrap();
            s.cpu_write32(0xe000_e010, 7).unwrap();
            s
        };
        let mut b = make();
        compare(&mut make(), &mut b, &[1, 4095, 4096, 4097, 8192, 20000]);
        assert_eq!(b.cpu().r[5], 4);
        if address == 0xe000_e01c {
            assert_eq!(b.cpu().r[0], 18750);
        }
    }
}

#[test]
fn sevonpend_event_at_the_run_limit() {
    let make = || {
        let mut s = machine(&[0xe7fe]);
        for (addr, value) in [(0xe000_ed10, 16), (0xe000_e014, 3), (0xe000_e010, 7)] {
            s.cpu_write32(addr, value).unwrap();
        }
        s
    };
    let mut b = make();
    compare(&mut make(), &mut b, &[4]);
    assert!(b.event_register());
}

#[test]
fn irq96_interrupts_usart_poll_at_180_mhz() {
    let (mut a, mut b) = (pll_r_poll(), pll_r_poll());
    compare(&mut a, &mut b, &[1, 100]);
    assert_eq!(b.sys_clk_hz(), 180_000_000);
    assert_eq!(b.cpu_read32(RCC_BASE + 8).unwrap() & 15, 15);
    for s in [&mut a, &mut b] {
        s.cpu_write32(USART2_BASE + 4, 0x41).unwrap();
        s.cpu_write32(0xe000_e20c, 1).unwrap();
    }
    compare(&mut a, &mut b, &[101, 102, 4099, 4100, 4101, 20000]);
    assert_eq!(b.cpu().r[4], 1);
    assert!(b.poll_ff_ticks() > 10000);
    let frames = b.bus_mut().take_tx_on_pin(PortId::A, 2);
    assert_eq!(a.bus_mut().take_tx_on_pin(PortId::A, 2), frames);
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].data, 0x41);
}

#[test]
fn tim2_update_interrupts_sr_and_cnt_polling() {
    for offset in [0x10, 0x24] {
        let make = || {
            let mut s = machine(&[0x6808, 0xe7fd]);
            s.bus_mut()
                .load_flash((16 + 28) * 4, &(FLASH_BASE + 0x241).to_le_bytes());
            s.bus_mut()
                .load_flash(0x240, &[0x1a, 0x60, 0x01, 0x36, 0x70, 0x47]);
            s.cpu_mut().r[1] = TIM2_BASE + offset;
            s.cpu_mut().r[3] = TIM2_BASE + 0x10;
            for (addr, value) in [
                (RCC_BASE + 0x40, 1),
                (TIM2_BASE + 0x2c, 4095),
                (TIM2_BASE + 0xc, 1),
                (TIM2_BASE, 1),
                (0xe000_e100, 1 << 28),
            ] {
                s.cpu_write32(addr, value).unwrap();
            }
            s
        };
        let mut b = make();
        compare(&mut make(), &mut b, &[1, 4095, 4096, 4097, 8192, 20000]);
        assert_eq!(b.cpu().r[6], 4);
    }
}
