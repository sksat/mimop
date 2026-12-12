use essiun_core::{bus::BusAccessor, time::Tick};
use essiun_stm32f103::{bus::Stm32f103Bus, gpio::PortId::*, memory_map::*};
#[test]
fn divider_latched_per_frame_and_f1_masks() {
    let mut b = Stm32f103Bus::new(None);
    for (a, v) in [
        (RCC_BASE + 24, 0x4004),
        (USART1_BASE + 8, 16),
        (USART1_BASE + 12, 0xa00c),
        (USART1_BASE + 20, 0x800),
        (USART1_BASE + 4, 1),
    ] {
        b.write32(&(), a, v).unwrap();
    }
    assert_eq!(b.read32(&(), USART1_BASE + 12).unwrap(), 0x200c);
    assert_eq!(b.read32(&(), USART1_BASE + 20).unwrap(), 0);
    assert_eq!(b.next_event(), Some(Tick(160)));
    b.write32(&(), RCC_BASE + 4, 4 << 11).unwrap();
    b.set_now(Tick(480));
    assert!(b.take_tx_on_pin(A, 9).is_empty());
    b.write8(&(), GPIOA_BASE + 4, 0x94).unwrap();
    b.write32(&(), USART1_BASE + 4, 2).unwrap();
    assert!(b.push_rx_on_pin(A, 10, 3, Tick(480)));
    b.set_now(Tick(800));
    assert_eq!(b.take_tx_on_pin(A, 9)[0].end, Tick(800));
    assert_eq!(b.read32(&(), USART1_BASE + 4).unwrap(), 3);
}

#[test]
fn apb1_routes_require_bonded_inputs() {
    use essiun_core::fault::UartLineError;
    let mut b = Stm32f103Bus::new(None);
    for (a, v) in [
        (RCC_BASE + 24, 0x7d),
        (RCC_BASE + 28, 3 << 17),
        (RCC_BASE + 4, 4 << 8),
        (USART2_BASE + 8, 16),
        (USART2_BASE + 12, 0x2004),
        (USART3_BASE + 8, 16),
        (USART3_BASE + 12, 0x2004),
    ] {
        b.write32(&(), a, v).unwrap();
    }
    b.write16(&(), GPIOA_BASE, 0x8444).unwrap();
    assert!(b.push_rx_error_on_pin(A, 3, 1, UartLineError::Framing, Tick(0)));
    assert!(b.push_rx_on_pin(B, 11, 2, Tick(0)));
    b.sync(Tick(320));
    assert_ne!(b.read32(&(), USART2_BASE).unwrap() & 2, 0);
    assert_eq!(b.read32(&(), USART2_BASE + 4).unwrap(), 1);
    assert_eq!(b.read32(&(), USART3_BASE + 4).unwrap(), 2);
    for (map, p, pin) in [(0x18, C, 11), (0x38, D, 9)] {
        b.write32(&(), AFIO_BASE + 4, map).unwrap();
        for (port, rx) in [(A, 3), (D, 6), (B, 11), (p, pin)] {
            assert!(!b.push_rx_on_pin(port, rx, 1, Tick(320)));
        }
    }
}
