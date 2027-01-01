mod common;

use common::{R, U, program, serial};
use mimop::{state::SaveState, time::Tick};
use mimop_stm32h743::{
    system::Stm32h743System,
    usart::{
        UsartId::{self, Lpuart1, Usart3},
        bit::*,
        reg,
    },
};

fn sleeper(id: UsartId, interrupt: u32) -> Stm32h743System {
    let mut s = program(&[0xbf30, 0xe7fe]);
    let irq = id.irq() as u32;
    // A non-returning handler keeps the accepted exception observable.
    s.bus_mut()
        .load_flash((16 + id.irq()) * 4, &0x0800_0201u32.to_le_bytes());
    s.bus_mut().load_flash(0x200, &0xe7feu16.to_le_bytes());
    let cr1 = CR1_UE | CR1_TE | CR1_RE | interrupt;
    if id == Lpuart1 {
        s.cpu_write32(R + 0xf4, 8).unwrap();
        s.cpu_write32(id.base() + reg::BRR, 16 * 256).unwrap();
    } else {
        s.cpu_write32(R + 0xe8, 1 << 18).unwrap();
        s.cpu_write32(id.base() + reg::BRR, 16).unwrap();
    }
    s.cpu_write32(id.base(), cr1).unwrap();
    s.cpu_write32(0xe000_e100 + irq / 32 * 4, 1 << (irq % 32))
        .unwrap();
    s
}

#[test]
fn serial_events_wake_wfi_identically_in_both_execution_modes() {
    for id in [Usart3, Lpuart1] {
        for interrupt in [CR1_RXNEIE, CR1_TCIE, CR1_IDLEIE] {
            let mut single = sleeper(id, interrupt);
            let mut batch = sleeper(id, interrupt);
            for s in [&mut single, &mut batch] {
                if interrupt == CR1_TCIE {
                    s.cpu_write32(id.base() + reg::TDR, 42).unwrap();
                } else {
                    assert!(s.push_rx(id, 42, Tick(20)));
                }
            }
            for end in [159, 181, 321, 350] {
                while single.current_tick() < Tick(end) {
                    assert!(single.step_one());
                }
                batch.run_until(Tick(end));
                assert_eq!(
                    batch.snapshot(),
                    single.snapshot(),
                    "{id:?} {interrupt} {end}"
                );
                if end == 159 {
                    assert!(batch.is_sleeping());
                }
            }
            assert_eq!(
                batch.snapshot().scs.icsr & 0x1ff,
                16 + id.irq() as u32,
                "{id:?} {interrupt}"
            );
        }
    }
}

#[test]
fn host_rx_wakes_an_already_sleeping_cpu() {
    for id in [Usart3, Lpuart1] {
        let mut s = sleeper(id, CR1_RXNEIE);
        s.run_until(Tick(10));
        assert!(s.is_sleeping());
        assert!(s.inject_rx(id, 42));
        s.run_until(Tick(12));
        assert_eq!(s.snapshot().scs.icsr & 0x1ff, 16 + id.irq() as u32);
    }
}

#[test]
fn pending_rx_survives_restore_and_clock_gating_until_rdr_read() {
    let mut s = program(&[0xe7fe]);
    serial(&mut s, CR1_UE | CR1_RE | CR1_RXNEIE);
    assert!(s.inject_rx(Usart3, 42));
    let mask = 1 << (Usart3.irq() % 32);
    let pending = |s: &Stm32h743System| s.snapshot().scs.nvic_pending[1] & mask;
    assert_eq!(pending(&s), mask);
    let mut restored = Stm32h743System::new(None);
    restored.restore_state(&s.save_state().unwrap()).unwrap();
    assert_eq!(pending(&restored), mask);
    for s in [&mut s, &mut restored] {
        s.cpu_write32(R + 0xe8, 0).unwrap();
        s.cpu_write32(0xe000_e284, mask).unwrap();
        assert!(s.step_one());
        assert_eq!(pending(s), 0);
        s.cpu_write32(R + 0xe8, 1 << 18).unwrap();
        assert!(s.step_one());
        assert_eq!(pending(s), mask);
        assert_eq!(s.cpu_read32(U + reg::RDR).unwrap(), 42);
        s.cpu_write32(0xe000_e284, mask).unwrap();
        assert!(s.step_one());
        assert_eq!(pending(s), 0);
    }
}

#[test]
fn restore_samples_a_register_change_before_the_next_instruction() {
    let mut s = program(&[0xe7fe]);
    serial(&mut s, CR1_UE | CR1_RE);
    assert!(s.inject_rx(Usart3, 42));
    // RXNE is high, but the NVIC has not sampled the new enable yet.
    s.cpu_write32(U, CR1_UE | CR1_RE | CR1_RXNEIE).unwrap();
    let mut restored = Stm32h743System::new(None);
    restored.restore_state(&s.save_state().unwrap()).unwrap();
    assert!(restored.step_one());
    let mask = 1 << (Usart3.irq() % 32);
    assert_eq!(restored.snapshot().scs.nvic_pending[1] & mask, mask);
}

#[test]
fn held_cts_survives_restore_and_release_wakes_wfi() {
    use mimop_stm32h743::gpio::PortId;
    let mut s = sleeper(Usart3, 0);
    s.cpu_write32(R + 0xe0, 8).unwrap();
    s.cpu_write32(0x58020c24, 7 << 12).unwrap();
    s.cpu_write32(0x58020c00, 2 << 22).unwrap();
    s.bus_mut().gpio_mut(PortId::D).set_external(11, Some(true));
    s.sample_gpio_inputs();
    s.cpu_write32(U + reg::CR3, CR3_CTSE | CR3_CTSIE).unwrap();
    s.cpu_write32(U + reg::TDR, 42).unwrap();
    s.run_until(Tick(350));
    let mut restored = s.fork().unwrap();
    for s in [&mut s, &mut restored] {
        s.run_until(Tick(600));
        assert!(s.is_sleeping());
        assert!(s.take_tx(Usart3).is_empty());
        assert_eq!(
            s.cpu_read32(U + reg::ISR).unwrap() & (ISR_CTS | ISR_CTSIF),
            0
        );
        s.bus_mut()
            .gpio_mut(PortId::D)
            .set_external(11, Some(false));
        s.sample_gpio_inputs();
        assert!(!s.is_sleeping());
        s.run_until(Tick(760));
        assert_eq!(s.take_tx(Usart3)[0].end, Tick(760));
        assert_eq!(s.snapshot().scs.icsr & 0x1ff, 16 + Usart3.irq() as u32);
    }
}

#[test]
fn timeout_survives_restore_and_matches_single_steps() {
    let mut s = sleeper(Usart3, 1 << 26);
    s.cpu_write32(U + reg::RTOR, 4).unwrap();
    s.cpu_write32(U + reg::CR2, CR2_RTOEN).unwrap();
    assert!(s.push_rx(Usart3, 42, Tick(20)));
    s.run_until(Tick(200));
    let mut restored = Stm32h743System::new(None);
    restored.restore_state(&s.save_state().unwrap()).unwrap();
    for end in [243, 244, 260] {
        s.run_until(Tick(end));
        while restored.current_tick() < Tick(end) {
            assert!(restored.step_one());
        }
        assert_eq!(s.snapshot(), restored.snapshot());
        assert_eq!(
            s.cpu_read32(U + reg::ISR).unwrap() & ISR_RTOF != 0,
            end >= 244
        );
    }
}

// RM0433 §48.5.14. USART3 slave receives PD9 on PD10 edges while PD11 is low.
#[test]
fn slave_pad_clock_and_select() {
    use mimop_stm32h743::gpio::PortId;
    let mut s = program(&[0xe7fe]);
    for (a, v) in [
        (R + 0xe0, 8),
        (R + 0xe8, 1 << 18),
        (0x58020c24, 0x7770),
        (0x58020c00, 0xa8 << 16),
        (U + reg::CR2, CR2_SLVEN),
        (U, 5),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    for nss in [true, false] {
        s.bus_mut().gpio_mut(PortId::D).set_external(11, Some(nss));
        for i in 0..8 {
            let mut g = s.bus_mut().gpio_mut(PortId::D);
            g.set_external(9, Some(0x96 >> i & 1 != 0));
            g.set_external(10, Some(true));
            g.set_external(10, Some(false));
        }
        assert_eq!(s.cpu_read32(U + reg::ISR).unwrap() & ISR_RXFNE != 0, !nss);
    }
    assert_eq!(s.cpu_read32(U + reg::RDR).unwrap(), 0x96);

    // Selecting the slave while CK is high is not a clock edge.
    for (pin, level) in [(11, true), (10, true), (11, false), (10, false)] {
        s.bus_mut()
            .gpio_mut(PortId::D)
            .set_external(pin, Some(level));
    }
    for i in 0..8 {
        let mut g = s.bus_mut().gpio_mut(PortId::D);
        g.set_external(9, Some(0x5a >> i & 1 != 0));
        g.set_external(10, Some(true));
        g.set_external(10, Some(false));
    }
    assert_eq!(s.cpu_read32(U + reg::RDR).unwrap(), 0x5a);
}
