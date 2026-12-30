mod common;
use mimop_core::{state::SaveState, time::Tick};
use mimop_stm32_common::ip::dma_channel::bit::*;
use mimop_stm32l476::{
    dma_map::{Request, request},
    gpio::PortId,
    memory_map::*,
    system::Stm32l476System,
};

fn setup(s: &mut Stm32l476System, d: u32, ch: u32, sel: u32, par: u32, n: u32) -> u32 {
    s.cpu_write32(RCC_BASE + 0x48, 3).unwrap();
    let c = d + 8 + 20 * (ch - 1);
    for (a, v) in [
        (d + 0xa8, sel << (4 * (ch - 1))),
        (c + 4, n),
        (c + 8, par),
        (c + 12, SRAM_BASE),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    c
}
#[test]
fn cselr_zero_and_undefined() {
    assert_eq!(request(0, 0, 0), Some(Request::Adc1));
    assert_eq!(request(0, 0, 15), None);
    let mut s = common::program(&[0xe7fe]);
    s.cpu_write32(RCC_BASE + 0x48, 1).unwrap();
    assert_eq!(s.cpu_read32(DMA1_BASE + 0xa8), Ok(0));
    s.cpu_write32(DMA1_BASE + 0xa8, !0).unwrap();
    assert_eq!(s.cpu_read32(DMA1_BASE + 0xa8), Ok(0x0fff_ffff));
}
#[test]
fn usart1_routes_and_unconnected_selector() {
    for (d, ch, sel) in [(DMA1_BASE, 4, 2), (DMA2_BASE, 6, 2), (DMA1_BASE, 4, 15)] {
        let mut s = common::program(&[0xe7fe]);
        s.cpu_write32(RCC_BASE + 0x60, 1 << 14).unwrap();
        s.cpu_write32(USART1_BASE + 8, 128).unwrap();
        s.cpu_write32(USART1_BASE, 9).unwrap();
        let c = setup(&mut s, d, ch, sel, USART1_BASE + 40, 1);
        s.cpu_write32(c, EN | DIR | TCIE).unwrap();
        s.run_until(Tick(3));
        assert_eq!(s.cpu_read32(c + 4), Ok(u32::from(sel == 15)));
        assert!(!s.is_halted());
    }
}
#[test]
fn cpu_starts_usart2_transcript() {
    let mut s = common::program(&[0x6008, 0xe7fe]);
    for (a, v) in [
        (RCC_BASE + 0x4c, 1),
        (GPIOA_BASE, 2 << 4),
        (GPIOA_BASE + 32, 7 << 8),
        (RCC_BASE + 0x58, 1 << 17),
        (USART2_BASE + 12, 16),
        (USART2_BASE + 8, 128),
        (USART2_BASE, 9),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s.bus_mut().load_sram(0, b"DMA");
    let c = setup(&mut s, DMA1_BASE, 7, 2, USART2_BASE + 40, 3);
    s.cpu_mut().r[0] = EN | DIR | MINC;
    s.cpu_mut().r[1] = c;
    s.run_until(Tick(650));
    assert_eq!(
        s.bus_mut()
            .take_tx_on_pin(PortId::A, 2)
            .iter()
            .map(|f| f.data as u8)
            .collect::<Vec<_>>(),
        b"DMA"
    );
}
#[test]
fn memory_pacing_half_and_complete_survive_restore() {
    for (d, ch, irq) in [
        (DMA1_BASE, 1, 11),
        (DMA2_BASE, 5, 60),
        (DMA2_BASE, 6, 68),
        (DMA2_BASE, 7, 69),
    ] {
        let mut s = common::program(&[0xe7fe]);
        s.bus_mut().load_sram(4, b"0123");
        let c = setup(&mut s, d, ch, 0, SRAM_BASE + 4, 4);
        s.cpu_write32(c, MEM2MEM | MINC | PINC | EN | TCIE | HTIE)
            .unwrap();
        s.run_until(Tick(2));
        assert_eq!(s.peek(SRAM_BASE, 4), Some(0x3130));
        assert_ne!(s.snapshot().scs.nvic_line[irq / 32] & (1 << (irq % 32)), 0);
        s.cpu_write32(d + 4, 1 << (4 * (ch - 1))).unwrap();
        let mut b = s.fork().unwrap();
        s.run_until(Tick(4));
        b.run_until(Tick(4));
        assert!(s.save_state().unwrap() == b.save_state().unwrap());
        assert_eq!(s.peek(SRAM_BASE, 4), Some(0x33323130));
        assert_ne!(s.snapshot().scs.nvic_line[irq / 32] & (1 << (irq % 32)), 0);
    }
}
#[test]
fn timer_dma_repeats_with_sticky_flags() {
    for (tim, dma, ch, sel, dier) in [
        (TIM1_BASE, DMA1_BASE, 6, 7, 1 << 8),
        (TIM8_BASE, DMA2_BASE, 1, 7, 1 << 8),
        (TIM15_BASE, DMA1_BASE, 5, 7, 1 << 8),
        (TIM16_BASE, DMA1_BASE, 3, 4, 1 << 8),
        (TIM16_BASE, DMA1_BASE, 6, 4, 1 << 8),
        (TIM17_BASE, DMA1_BASE, 1, 5, 1 << 8),
        (TIM17_BASE, DMA1_BASE, 7, 5, 1 << 8),
        (TIM6_BASE, DMA1_BASE, 3, 6, 1 << 8),
        (TIM2_BASE, DMA1_BASE, 5, 4, 1 << 9),
    ] {
        let mut s = common::program(&[0xe7fe]);
        let c = setup(&mut s, dma, ch, sel, GPIOA_BASE + 0x14, 3);
        s.bus_mut().load_sram(0, &[1, 2, 3]);
        for (a, v) in [
            (RCC_BASE + 0x4c, 1),
            (RCC_BASE + 0x58, 0x11),
            (RCC_BASE + 0x60, 0x72800),
            (tim + 44, 3),
            (tim + 12, dier),
            (c, EN | DIR | MINC),
            (tim, 1),
        ] {
            s.cpu_write32(a, v).unwrap();
        }
        for i in 1..=3 {
            s.run_until(Tick(i * 4));
            assert_eq!(s.cpu_read32(c + 4), Ok(3 - i as u32));
            assert_eq!(s.cpu_read32(GPIOA_BASE + 0x14), Ok(i as u32));
        }
    }
}
#[test]
fn capture_dma_reads_ccr_on_pa0_edge() {
    let mut s = common::program(&[0xe7fe]);
    let c = setup(&mut s, DMA1_BASE, 5, 4, TIM2_BASE + 52, 1);
    for (a, v) in [
        (RCC_BASE + 0x4c, 1),
        (GPIOA_BASE, 2),
        (GPIOA_BASE + 32, 1),
        (RCC_BASE + 0x58, 1),
        (TIM2_BASE + 44, 99),
        (TIM2_BASE + 24, 1),
        (TIM2_BASE + 32, 1),
        (TIM2_BASE + 12, 1 << 9),
        (c, EN),
        (TIM2_BASE, 1),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s.run_until(Tick(42));
    s.bus_mut().set_external(PortId::A, 0, Some(true));
    s.run_until(Tick(43));
    assert_eq!(s.peek(SRAM_BASE, 1), Some(42));
}

#[test]
fn usart3_and_lpuart_rx_consume_rdr() {
    for (d, ch, sel, en, gate, uart, pin, af) in [
        (DMA1_BASE, 3, 2, 0x58, 1 << 18, USART3_BASE, 5, 7),
        (DMA2_BASE, 7, 4, 0x5c, 1, LPUART1_BASE, 0, 8),
    ] {
        let mut s = common::program(&[0xe7fe]);
        let c = setup(&mut s, d, ch, sel, uart + 36, 1);
        for (a, v) in [
            (RCC_BASE + 0x4c, 4),
            (GPIOC_BASE, 2 << (2 * pin)),
            (GPIOC_BASE + 32, af << (4 * pin)),
            (RCC_BASE + en, gate),
            (uart + 8, 64),
            (uart, 5),
            (c, EN),
        ] {
            s.cpu_write32(a, v).unwrap();
        }
        assert!(s.inject_rx_on_pin(PortId::C, pin, 77));
        s.run_until(Tick(1));
        assert_eq!(s.peek(SRAM_BASE, 1), Some(77));
        assert_eq!(s.cpu_read32(uart + 28).unwrap() & 32, 0);
    }
}
#[test]
fn mismatched_direction_or_data_register_halts() {
    for (par, dir) in [(USART2_BASE + 40, 0), (USART2_BASE + 36, DIR)] {
        let mut s = common::program(&[0xe7fe]);
        let c = setup(&mut s, DMA1_BASE, 7, 2, par, 1);
        s.cpu_write32(c, EN | dir).unwrap();
        assert!(!s.step_one());
        assert!(s.halt_reason().unwrap().contains("DMA1"));
    }
}

#[test]
fn spi_i2c_requests_require_matching_address_and_direction() {
    for (ch, sel, par, flags) in [
        (2, 1, SPI2_BASE + 12, EN),
        (3, 1, SPI1_BASE + 12, EN),
        (6, 3, I2C1_BASE + 36, EN | DIR),
        (7, 3, I2C1_BASE + 36, EN | DIR),
    ] {
        let mut s = common::program(&[0xe7fe]);
        let c = setup(&mut s, DMA1_BASE, ch, sel, par, 1);
        s.cpu_write32(c, flags).unwrap();
        assert!(!s.step_one());
        assert!(s.halt_reason().unwrap().contains("request address"));
    }
}

#[test]
fn flash_dma_waits_only_for_the_erasing_bank() {
    for bank in [0, 0x80000] {
        let mut s = common::program(&[0xe7fe]);
        s.bus_mut().load_flash(0x80000, &[42]);
        s.bus_mut().load_flash(0x1000, &[43]);
        let c = setup(
            &mut s,
            DMA1_BASE,
            1,
            0,
            FLASH_BASE + if bank == 0 { 0x1000 } else { bank },
            1,
        );
        for k in [0x45670123, 0xcdef89ab] {
            s.cpu_write32(FLASH_INTERFACE_BASE + 8, k).unwrap();
        }
        s.cpu_write32(FLASH_INTERFACE_BASE + 20, 0x10802).unwrap();
        s.cpu_write32(c, EN | MEM2MEM).unwrap();
        s.run_until(Tick(4));
        assert_eq!(s.peek(SRAM_BASE, 1), Some(if bank == 0 { 43 } else { 0 }));
        if bank != 0 {
            s.run_until(Tick(100000));
            assert_eq!(s.peek(SRAM_BASE, 1), Some(255));
        }
    }
}
