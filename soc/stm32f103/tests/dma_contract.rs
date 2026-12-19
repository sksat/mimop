mod common;
use essiun_core::{bus::BusAccessor, time::Tick};
use essiun_stm32f103::{bus::Stm32f103Bus, gpio::PortId::A, memory_map::*};
const D: u32 = 0x40020000;
fn configure(b: &mut Stm32f103Bus, ch: u32, par: u32, mar: u32, n: u32, ccr: u32) {
    let c = D + 8 + (ch - 1) * 20;
    for (a, v) in [(c + 8, par), (c + 12, mar), (c + 4, n), (c, ccr)] {
        b.write32(&(), a, v).unwrap();
    }
}
#[test]
fn mem2mem_one_item_per_tick_and_channel_vectors() {
    for i in 0..7 {
        let mut s = common::program(&[0xe7fe]);
        let b = s.bus_mut();
        b.load_sram(0, b"test");
        b.write32(&(), D + 12, 42).unwrap();
        b.write32(&(), RCC_BASE + 20, 1).unwrap();
        assert_eq!(b.read32(&(), D + 12).unwrap(), 0);
        configure(b, i + 1, SRAM_BASE, SRAM_BASE + 4, 4, 0x40c7);
        assert_eq!(b.next_event(), Some(Tick(1)));
        s.run_until(Tick(2));
        assert_eq!(s.cpu_read32(D).unwrap(), 5 << (i * 4));
        assert_eq!(s.cpu_read32(0xe000e200).unwrap(), 1 << (11 + i));
        s.cpu_write32(D + 4, 1 << (4 * i)).unwrap();
        s.run_until(Tick(4));
        assert_eq!(s.cpu_read32(D).unwrap(), 3 << (i * 4));
        assert_eq!(s.peek(SRAM_BASE + 4, 4), Some(u32::from_le_bytes(*b"test")));
    }
}
#[test]
fn transfer_error_and_unsupported() {
    let mut s = common::program(&[0xe7fe]);
    s.cpu_write32(RCC_BASE + 20, 1).unwrap();
    configure(s.bus_mut(), 1, 0x60000000, SRAM_BASE, 1, 0x4009);
    s.run_until(Tick(2));
    assert_eq!(s.cpu_read32(D).unwrap(), 9);
    assert_ne!(s.cpu_read32(0xe000e200).unwrap() & 2048, 0);
    s.cpu_write32(D + 4, 1).unwrap();
    s.cpu_write32(D + 8, 0x4021).unwrap();
    s.step_one();
    assert!(s.halt_reason().unwrap().contains("unsupported:"));
}
#[test]
fn tx_level_consumed_once_and_circular_rx_survives_large_step() {
    let mut b = Stm32f103Bus::new(None);
    b.load_sram(0, b"abc");
    for (a, v) in [
        (RCC_BASE + 20, 1),
        (RCC_BASE + 24, 0x4004),
        (GPIOA_BASE + 4, 0x444444a4),
        (USART1_BASE + 8, 16),
        (USART1_BASE + 12, 0x200c),
        (USART1_BASE + 20, 0xc0),
    ] {
        b.write32(&(), a, v).unwrap();
    }
    configure(&mut b, 4, USART1_BASE + 4, SRAM_BASE, 3, 0x93);
    configure(&mut b, 5, USART1_BASE + 4, SRAM_BASE + 4, 2, 0xa1);
    for i in 0..3 {
        assert!(b.push_rx_on_pin(A, 10, i + 1, Tick(160 * u64::from(i))));
    }
    b.set_now(Tick(159));
    assert_eq!(b.read32(&(), D + 72).unwrap(), 2);
    b.set_now(Tick(800));
    assert_eq!(b.read16(&(), SRAM_BASE + 4).unwrap(), 0x203);
    assert_eq!(b.read32(&(), D + 92).unwrap(), 1);
    assert_eq!(
        b.take_tx_on_pin(A, 9)
            .iter()
            .map(|f| (f.data, f.end.0))
            .collect::<Vec<_>>(),
        [(97, 320), (98, 480), (99, 640)]
    );
}

#[test]
fn apb1_fixed_requests_and_immediate_rx() {
    use essiun_stm32f103::gpio::PortId::B;
    for (u, tx, rx, p, pin) in [(USART2_BASE, 7, 6, A, 2), (USART3_BASE, 2, 3, B, 10)] {
        let mut b = Stm32f103Bus::new(None);
        b.load_sram(0, b"Z");
        for (a, v) in [
            (RCC_BASE + 20, 1),
            (RCC_BASE + 24, 12),
            (RCC_BASE + 28, 3 << 17),
            (p.base() + 4 * (pin / 8), 0x44444a44),
            (u + 8, 16),
            (u + 12, 0x200c),
            (u + 20, 0xc0),
        ] {
            b.write32(&(), a, v).unwrap();
        }
        configure(&mut b, tx, u + 4, SRAM_BASE, 1, 0x11);
        configure(&mut b, rx, u + 4, SRAM_BASE + 1, 2, 0x81);
        assert!(b.inject_rx_on_pin(p, pin as usize + 1, 42, Tick(0)));
        assert_eq!(b.read8(&(), SRAM_BASE + 1).unwrap(), 42);
        assert_eq!(b.read32(&(), u).unwrap() & 32, 0);
        b.set_now(Tick(640));
        assert_eq!(b.read32(&(), D + 12 + (rx - 1) * 20).unwrap(), 1);
        assert_eq!(b.take_tx_on_pin(p, pin as usize)[0].data, 90);
    }
}

#[test]
fn paused_memory_copy_restore_and_request_validation() {
    use essiun_core::state::SaveState;
    let mut s = common::program(&[0xe7fe]);
    s.cpu_write32(RCC_BASE + 20, 1).unwrap();
    s.bus_mut().load_flash(0x300, b"abcd");
    configure(s.bus_mut(), 2, FLASH_BASE + 0x300, SRAM_BASE, 4, 0x40c1);
    s.run_until(Tick(1));
    s.cpu_write32(RCC_BASE + 20, 0).unwrap();
    s.run_until(Tick(30));
    assert_eq!(s.peek(SRAM_BASE, 4), Some(97));
    s.cpu_write32(RCC_BASE + 20, 1).unwrap();
    let mut restored = s.fork().unwrap();
    assert_eq!(restored.bus().next_event(), Some(Tick(31)));
    s.run_until(Tick(33));
    for _ in 0..3 {
        assert!(restored.step_one());
    }
    assert_eq!(s.save_state().unwrap(), restored.save_state().unwrap());
    assert_eq!(s.peek(SRAM_BASE, 4), Some(u32::from_le_bytes(*b"abcd")));
    for (par, ccr) in [
        (USART2_BASE + 4, 0x11),
        (USART1_BASE + 4, 0x51),
        (USART1_BASE + 4, 1),
        (USART1_BASE + 4, 0x311),
    ] {
        let mut b = Stm32f103Bus::new(None);
        b.write32(&(), RCC_BASE + 20, 1).unwrap();
        // Channel 4 can also be timer-paced. Assert USART1_TX to require DR acknowledgement.
        for (a, v) in [
            (RCC_BASE + 24, 1 << 14),
            (USART1_BASE + 8, 16),
            (USART1_BASE + 12, 0x2008),
            (USART1_BASE + 20, 128),
        ] {
            b.write32(&(), a, v).unwrap();
        }
        configure(&mut b, 4, par, SRAM_BASE, 1, ccr);
        assert!(b.take_unsupported().unwrap().starts_with("unsupported:"));
    }
}

#[test]
fn gated_rx_request_survives_restore_until_acknowledged() {
    use essiun_core::state::SaveState;
    let mut s = common::program(&[0xe7fe]);
    for (a, v) in [
        (RCC_BASE + 20, 1),
        (RCC_BASE + 24, 0x4004),
        (USART1_BASE + 8, 16),
        (USART1_BASE + 12, 0x2004),
        (USART1_BASE + 20, 0x40),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    configure(s.bus_mut(), 5, USART1_BASE + 4, SRAM_BASE, 2, 0x81);
    s.cpu_write32(RCC_BASE + 20, 0).unwrap();
    assert!(s.inject_rx_on_pin(A, 10, 0x5a));
    assert_eq!(s.peek(SRAM_BASE, 2), Some(0));
    let mut restored = common::program(&[0xe7fe]);
    restored.restore_state(&s.save_state().unwrap()).unwrap();
    for soc in [&mut s, &mut restored] {
        soc.cpu_write32(RCC_BASE + 20, 1).unwrap();
        soc.run_until(Tick(500));
        assert_eq!(soc.peek(SRAM_BASE, 2), Some(0x5a));
        assert_eq!(soc.cpu_read32(D + 92).unwrap(), 1);
    }
    assert_eq!(s.save_state().unwrap(), restored.save_state().unwrap());
}
