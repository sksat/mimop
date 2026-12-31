mod common;
use mimop::time::Tick;
use mimop_stm32l476::{memory_map::*, usart::UsartId::*};
#[test]
fn fractional_kernel_ratio_and_no_fifo() {
    let mut s = common::program(&[0xe7fe]);
    s.cpu_write32(RCC_BASE, 0x163).unwrap();
    s.run_until(Tick(100));
    s.cpu_write32(RCC_BASE + 0x4c, 1).unwrap();
    s.cpu_write32(GPIOA_BASE, 2 << 4).unwrap();
    s.cpu_write32(GPIOA_BASE + 32, 7 << 8).unwrap();
    s.cpu_write32(RCC_BASE + 0x58, 1 << 17).unwrap();
    s.cpu_write32(RCC_BASE + 0x88, 2 << 2).unwrap();
    s.cpu_write32(USART2_BASE + 12, 160).unwrap();
    s.cpu_write32(USART2_BASE, 9 | 1 << 29).unwrap();
    assert_eq!(s.cpu_read32(USART2_BASE), Ok(9));
    s.cpu_write32(USART2_BASE + 40, 65).unwrap();
    assert_eq!(s.bus().usart(Usart2).frame_ticks(), Some(400));
    s.run_until(Tick(900));
    assert_eq!(
        s.bus_mut()
            .take_tx_on_pin(mimop_stm32l476::gpio::PortId::A, 2)[0]
            .data,
        65
    );
}

#[test]
fn lse_frame_and_queued_rx_survive_restore() {
    use mimop::state::SaveState;
    use mimop_stm32l476::gpio::PortId;
    let mut s = common::program(&[0xe7fe]);
    s.cpu_write32(RCC_BASE + 0x58, 1 << 28).unwrap();
    s.cpu_write32(PWR_BASE, 0x300).unwrap();
    s.cpu_write32(RCC_BASE + 0x90, 1).unwrap();
    s.run_until(Tick(100));
    s.cpu_write32(RCC_BASE + 0x4c, 4).unwrap();
    s.cpu_write32(GPIOC_BASE, 2).unwrap();
    s.cpu_write32(GPIOC_BASE + 32, 8).unwrap();
    s.cpu_write32(RCC_BASE + 0x5c, 1).unwrap();
    s.cpu_write32(RCC_BASE + 0x88, 3 << 10).unwrap();
    s.cpu_write32(LPUART1_BASE + 12, 1024).unwrap();
    s.cpu_write32(LPUART1_BASE, 5).unwrap();
    assert_eq!(s.bus().usart(Lpuart1).frame_ticks(), Some(4882));
    assert!(s.push_rx_on_pin(PortId::C, 0, 0x5a, Tick(200)));
    let mut b = common::program(&[0xe7fe]);
    b.restore_state(&s.save_state().unwrap()).unwrap();
    for sys in [&mut s, &mut b] {
        sys.run_until(Tick(5081));
        assert_eq!(sys.cpu_read32(LPUART1_BASE + 28).unwrap() & 32, 0);
        sys.run_until(Tick(5082));
        assert_eq!(sys.cpu_read32(LPUART1_BASE + 36), Ok(0x5a));
    }
    assert!(b.save_state().unwrap() == s.save_state().unwrap());
}

#[test]
fn usart2_pa0_pa1_flow() {
    use mimop_stm32l476::gpio::PortId::A;
    let mut s = common::program(&[0xe7fe]);
    s.cpu_write32(RCC_BASE + 0x58, 1 << 17).unwrap();
    {
        let mut p = s.bus_mut().gpio_mut(A);
        p.write(0, 10, !0);
        p.write(32, 0x77, !0);
    }
    s.cpu_write32(USART2_BASE + 12, 16).unwrap();
    s.cpu_write32(USART2_BASE + 8, 0x700).unwrap();
    s.cpu_write32(USART2_BASE, 13).unwrap();
    s.bus_mut().gpio_mut(A).set_external(0, Some(true));
    assert!(s.bus().usart(Usart2).cts_irq());
    s.bus_mut().usart_mut(Usart2).push_rx(1, Tick(0));
    s.run_until(Tick(161));
    assert_ne!(s.bus().gpio(A).pad_levels() & 2, 0);
    s.cpu_read32(USART2_BASE + 36).unwrap();
    assert_eq!(s.bus().gpio(A).pad_levels() & 2, 0);
}
