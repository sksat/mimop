mod common;

use essiun_core::time::Tick;
use essiun_stm32f103::{gpio::PortId, memory_map as m};

#[test]
fn blink_and_tx() {
    let make = || {
        // Set PA0, send a byte, wait for TC, clear PA0 and repeat.
        let mut s = common::program(&[0x6011, 0x6043, 0x6804, 0x0664, 0xd5fc, 0x6051, 0xe7f8]);
        s.cpu_write32(m::RCC_BASE + 0x18, 4).unwrap();
        s.cpu_write32(m::RCC_BASE + 0x1c, 1 << 17).unwrap();
        s.cpu_write32(m::GPIOA_BASE, 0x4444_4b41).unwrap();
        s.cpu_write32(m::USART2_BASE + 8, 100).unwrap();
        s.cpu_write32(m::USART2_BASE + 12, 0x2008).unwrap();
        s.cpu_mut().r[..4].copy_from_slice(&[m::USART2_BASE, 1, m::GPIOA_BASE + 16, 65]);
        s.bus_mut().set_pad_edge_recording(true);
        s
    };
    let mut reference = make();
    for _ in 0..5000 {
        assert!(reference.step_one());
    }
    let edges = reference.bus_mut().take_pad_edges();
    let tx = reference.bus_mut().take_tx_on_pin(PortId::A, 2);
    assert!(edges.len() > 4 && tx.len() > 2);
    for chunk in [7, 317, 5000] {
        let mut s = make();
        while s.current_tick() < Tick(5000) {
            s.run_until(Tick((s.current_tick().0 + chunk).min(5000)));
            assert!(!s.is_halted());
        }
        assert_eq!(s.snapshot(), reference.snapshot());
        assert_eq!(s.bus_mut().take_pad_edges(), edges);
        assert_eq!(s.bus_mut().take_tx_on_pin(PortId::A, 2), tx);
        if chunk == 5000 {
            assert!(s.poll_ff_ticks() > 3000);
        }
    }
}
