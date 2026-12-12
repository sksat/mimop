mod common;

use essiun_core::{fault::UartLineError, time::Tick};
use essiun_stm32f103::{gpio::PortId::A, memory_map as m, system::Stm32f103System, usart::UsartId};

fn machine() -> Stm32f103System {
    let mut s = common::program(&[0xe7fe]);
    // Read SR then DR in the USART2 handler before returning.
    s.bus_mut()
        .load_flash(0x200, &[0x01, 0x68, 0x42, 0x68, 0x70, 0x47]);
    s.cpu_mut().r[0] = m::USART2_BASE;
    s.cpu_write32(m::RCC_BASE + 0x18, 4).unwrap();
    s.cpu_write32(m::RCC_BASE + 0x1c, 1 << 17).unwrap();
    s.cpu_write32(m::GPIOA_BASE, 0x4444_4b44).unwrap();
    s.cpu_write32(m::USART2_BASE + 8, 10).unwrap();
    s.cpu_write32(m::USART2_BASE + 12, 0x202c).unwrap();
    s.cpu_write32(0xe000_e104, 1 << 6).unwrap();
    s
}

fn check_deadline(s: &Stm32f103System) {
    let fresh = UsartId::ALL
        .into_iter()
        .filter_map(|id| s.bus().usart(id).next_event())
        .min();
    assert_eq!(s.bus().next_event(), fresh, "tick {:?}", s.current_tick());
}

#[test]
fn serial_deadlines_match_fresh_scans() {
    let mut cached = machine();
    let mut reference = machine();
    let mut entries = Vec::new();
    for tick in 0..900 {
        for s in [&mut cached, &mut reference] {
            match tick {
                1 | 260 => s
                    .cpu_write32(m::USART2_BASE + 4, tick as u32 & 0xff)
                    .unwrap(),
                5 => assert!(s.push_rx_on_pin(A, 3, 42, Tick(9))),
                40 => s.cpu_write32(m::RCC_BASE + 4, 4 << 8).unwrap(),
                230 => assert!(s.inject_rx_on_pin(A, 3, 43)),
                310 => s.cpu_write32(m::RCC_BASE + 4, 0).unwrap(),
                400 => assert!(s.push_rx_error_on_pin(A, 3, 44, UartLineError::Framing, Tick(400))),
                550 => {
                    s.cpu_read32(m::USART2_BASE).unwrap();
                    s.cpu_read32(m::USART2_BASE + 4).unwrap();
                }
                700 => assert!(s.bus_mut().usart_mut(UsartId::Two).push_rx(45, Tick(705))),
                _ => {}
            }
        }
        check_deadline(&cached);
        // Force a fresh scan on every reference boundary.
        reference.bus_mut().usart_mut(UsartId::Two);
        assert!(reference.step_one());
        assert!(cached.step_one());
        check_deadline(&cached);
        let snapshot = cached.snapshot();
        assert_eq!(snapshot, reference.snapshot(), "tick {tick}");
        if snapshot.cpu.pc == m::FLASH_BASE + 0x202 {
            entries.push(tick);
        }
    }
    let frames = cached.bus_mut().take_tx_on_pin(A, 2);
    assert_eq!(frames, reference.bus_mut().take_tx_on_pin(A, 2));
    assert_eq!(entries, [109, 230, 500, 805]);
    assert_eq!(frames.len(), 2);
    assert_eq!((frames[0].data, frames[0].end), (1, Tick(300)));
    assert_eq!((frames[1].data, frames[1].end), (4, Tick(500)));
}

#[test]
fn restore_preserves_and_reset_cancels_in_flight_tx() {
    let mut s = machine();
    s.cpu_write32(m::USART2_BASE + 4, 65).unwrap();
    assert!(s.step_one());
    let deadline = s.bus().next_event().unwrap();
    let mut restored = s.fork().unwrap();
    assert_eq!(restored.bus().next_event(), Some(deadline));

    restored.cpu_write32(m::RCC_BASE + 0x10, 1 << 17).unwrap();
    assert_eq!(restored.bus().next_event(), None);
    s.reset().unwrap();
    assert_eq!(s.bus().next_event(), None);
}
