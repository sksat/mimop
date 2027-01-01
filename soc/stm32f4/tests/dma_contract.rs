use mimop::bus::BusAccessor;
use mimop::time::Tick;
use mimop_stm32f4::system::Stm32f411System;
use mimop_stm32f4::{bus::Stm32f411Bus, gpio::PortId, memory_map as m, rcc::reg};
use proptest::prelude::*;

fn write(bus: &mut Stm32f411Bus, address: u32, value: u32) {
    bus.write32(&(), address, value).unwrap();
}

fn read(bus: &mut Stm32f411Bus, address: u32) -> u32 {
    bus.read32(&(), address).unwrap()
}

fn tx_setup(count: u32) -> (Stm32f411Bus, u32) {
    let mut bus = Stm32f411Bus::new(None);
    write(&mut bus, m::RCC_BASE + reg::AHB1ENR, (1 << 21) | 1);
    write(&mut bus, m::RCC_BASE + reg::APB1ENR, 1 << 17);
    write(&mut bus, m::GPIOA_BASE, 0xa800_0020);
    write(&mut bus, m::GPIOA_BASE + 0x20, 7 << 8);
    write(&mut bus, m::USART2_BASE + 8, 10);
    write(&mut bus, m::USART2_BASE + 12, 0x2008);
    write(&mut bus, m::USART2_BASE + 20, 1 << 7);
    bus.set_now(Tick(100));
    for i in 0..count {
        bus.write8(&(), m::SRAM_BASE + i, b'A' + i as u8).unwrap();
    }
    let stream = m::DMA1_BASE + 0x10 + 6 * 0x18;
    write(&mut bus, stream + 4, count);
    write(&mut bus, stream + 8, m::USART2_BASE + 4);
    write(&mut bus, stream + 12, m::SRAM_BASE);
    (bus, stream)
}

#[test]
fn tx_stale_tc_requires_software_clear_and_last_stop_bit_restores_it() {
    // RM0383 §19.3.13: software writes zero to TC before enabling TX DMA.
    let (mut bus, stream) = tx_setup(2);
    assert_ne!(
        bus.usart(mimop_stm32f4::usart::UsartId::Two)
            .config(0)
            .unwrap()
            & (1 << 6),
        0
    );
    write(&mut bus, stream, 4 << 25 | 1 << 6 | 1 << 10 | 1);
    assert_ne!(
        bus.usart(mimop_stm32f4::usart::UsartId::Two)
            .config(0)
            .unwrap()
            & (1 << 6),
        0
    );
    write(&mut bus, m::USART2_BASE, !(1 << 6));
    bus.set_now(Tick(299));
    assert_eq!(
        bus.usart(mimop_stm32f4::usart::UsartId::Two)
            .config(0)
            .unwrap()
            & (1 << 6),
        0
    );
    bus.set_now(Tick(300));
    assert_ne!(
        bus.usart(mimop_stm32f4::usart::UsartId::Two)
            .config(0)
            .unwrap()
            & (1 << 6),
        0
    );
}

#[test]
fn tx_tc_cleared_before_enable_rises_at_last_frame_end() {
    let (mut bus, stream) = tx_setup(2);
    write(&mut bus, m::USART2_BASE, !(1 << 6));
    write(&mut bus, stream, 4 << 25 | 1 << 6 | 1 << 10 | 1);
    for tick in [100, 199, 200, 299] {
        bus.set_now(Tick(tick));
        assert_eq!(
            bus.usart(mimop_stm32f4::usart::UsartId::Two)
                .config(0)
                .unwrap()
                & (1 << 6),
            0,
            "tick={tick}"
        );
    }
    bus.set_now(Tick(300));
    assert_ne!(
        bus.usart(mimop_stm32f4::usart::UsartId::Two)
            .config(0)
            .unwrap()
            & (1 << 6),
        0
    );
}

#[test]
fn tx_dma_does_not_arm_usart_sr_read_latch() {
    // RM0383 §19.6.1: ORE clears only after a software SR read followed by DR read.
    let (mut bus, stream) = tx_setup(1);
    write(&mut bus, m::USART2_BASE + 12, 0x200c);
    write(&mut bus, stream, 4 << 25 | 1 << 6 | 1);
    bus.usart_mut(mimop_stm32f4::usart::UsartId::Two)
        .inject_rx(b'A' as u16, Tick(100));
    bus.usart_mut(mimop_stm32f4::usart::UsartId::Two)
        .inject_rx(b'B' as u16, Tick(100));
    let usart = mimop_stm32f4::usart::UsartId::Two;
    assert_ne!(bus.usart(usart).config(0).unwrap() & (1 << 3), 0);
    let _ = read(&mut bus, m::USART2_BASE + 4);
    assert_ne!(bus.usart(usart).config(0).unwrap() & (1 << 3), 0);
    let _ = read(&mut bus, m::USART2_BASE);
    let _ = read(&mut bus, m::USART2_BASE + 4);
    assert_eq!(bus.usart(usart).config(0).unwrap() & (1 << 3), 0);
}

#[test]
fn tx_disable_sets_completion_and_preserves_remaining_count() {
    // RM0383 §9.3.17: suspension signals completion and preserves NDTR.
    let (mut bus, stream) = tx_setup(3);
    write(&mut bus, stream, 4 << 25 | 1 << 6 | 1 << 10 | 1);
    assert_eq!(read(&mut bus, stream + 4), 1);
    write(&mut bus, stream, 4 << 25 | 1 << 6 | 1 << 10);
    assert_eq!(read(&mut bus, stream) & 1, 0);
    bus.set_now(Tick(400));
    assert_eq!(read(&mut bus, stream + 4), 1);
    assert_ne!(read(&mut bus, m::DMA1_BASE + 4) & (1 << 21), 0);
    assert_eq!(bus.take_tx_on_pin(PortId::A, 2).len(), 2);
}

#[test]
fn tx_abort_requires_flag_clear_before_restart() {
    let (mut bus, stream) = tx_setup(3);
    let cr = 4 << 25 | 1 << 6 | 1 << 10 | 1 << 4;
    write(&mut bus, stream, cr | 1);
    write(&mut bus, stream, cr);
    assert!(bus.dma_irq(0, 6));
    assert_eq!(read(&mut bus, stream + 4), 1);
    write(&mut bus, stream + 4, 1);
    write(&mut bus, stream, cr | 1);
    assert_eq!(read(&mut bus, stream) & 1, 0);
    write(&mut bus, m::DMA1_BASE + 12, 0x3d << 16);
    write(&mut bus, stream + 4, 1);
    write(&mut bus, stream + 12, m::SRAM_BASE + 2);
    write(&mut bus, stream, cr | 1);
    bus.set_now(Tick(200));
    assert_eq!(read(&mut bus, stream + 4), 0);
    bus.set_now(Tick(400));
    assert_eq!(bus.take_tx_on_pin(PortId::A, 2).len(), 3);
}

#[test]
fn direct_mode_forces_sizes_and_bursts_and_m2m_forces_fifo() {
    let (mut bus, stream) = tx_setup(1);
    write(
        &mut bus,
        stream,
        4 << 25 | 1 << 6 | 1 << 10 | 2 << 13 | 1 << 21 | 1 << 23 | 1,
    );
    assert_eq!(
        read(&mut bus, stream) & ((3 << 13) | (3 << 21) | (3 << 23)),
        0
    );
    assert_eq!(bus.take_unsupported(), None);
    let st = m::DMA2_BASE + 0x10;
    write(
        &mut bus,
        m::RCC_BASE + reg::AHB1ENR,
        (1 << 21) | (1 << 22) | 1,
    );
    write(&mut bus, st + 4, 1);
    write(&mut bus, st + 8, m::SRAM_BASE);
    write(&mut bus, st + 12, m::SRAM_BASE + 8);
    write(&mut bus, st, 2 << 6 | 1);
    assert_ne!(read(&mut bus, st + 20) & (1 << 2), 0);
}

#[test]
fn active_double_buffer_address_write_sets_teif_and_disables() {
    let mut bus = Stm32f411Bus::new(None);
    write(&mut bus, m::RCC_BASE + reg::AHB1ENR, 1 << 21);
    write(&mut bus, m::RCC_BASE + reg::APB1ENR, 1 << 17);
    write(&mut bus, m::USART2_BASE + 12, 0x2004);
    write(&mut bus, m::USART2_BASE + 20, 1 << 6);
    let st = m::DMA1_BASE + 0x10 + 5 * 0x18;
    write(&mut bus, st + 4, 2);
    write(&mut bus, st + 8, m::USART2_BASE + 4);
    write(&mut bus, st + 12, m::SRAM_BASE + 16);
    write(&mut bus, st + 16, m::SRAM_BASE + 32);
    write(&mut bus, st, 4 << 25 | 1 << 18 | 1);
    write(&mut bus, st + 12, m::SRAM_BASE + 48);
    assert_eq!(read(&mut bus, st + 12), m::SRAM_BASE + 16);
    assert_eq!(read(&mut bus, st) & 1, 0);
    assert_ne!(read(&mut bus, m::DMA1_BASE + 4) & (1 << 9), 0);

    write(&mut bus, m::DMA1_BASE + 12, 1 << 9);
    write(&mut bus, st + 4, 2);
    write(&mut bus, st, 4 << 25 | 1 << 18 | 1 << 19 | 1);
    write(&mut bus, st + 16, m::SRAM_BASE + 48);
    assert_eq!(read(&mut bus, st + 16), m::SRAM_BASE + 32);
    assert_eq!(read(&mut bus, st) & 1, 0);
    assert_ne!(read(&mut bus, m::DMA1_BASE + 4) & (1 << 9), 0);
}

#[test]
fn software_disable_completes_normal_circular_and_double_buffer_streams() {
    use mimop_stm32f4::dma::Dma;
    for mode in [0, 1 << 8, 1 << 18] {
        let mut dma = Dma::new();
        dma.write(0x14, 5, u32::MAX);
        dma.write(0x10, mode | 1 << 4 | 1, u32::MAX);
        dma.streams[0].ndtr = 3;
        dma.write(0x10, mode | 1 << 4, u32::MAX);
        assert_eq!(dma.read(0x10) & 1, 0, "mode={mode:#x}");
        assert_eq!(dma.read(0x14), 3, "mode={mode:#x}");
        assert_ne!(dma.read(0) & (1 << 5), 0, "mode={mode:#x}");
        assert!(dma.irq(0), "mode={mode:#x}");
    }
}

#[test]
fn htif_uses_ceiling_half_count_for_odd_and_even_ndtr() {
    // RM0383 §9.3.16: USART RX requests accept one item at each frame boundary.
    for (count, half_tick) in [(3, 200), (4, 200)] {
        let mut bus = Stm32f411Bus::new(None);
        write(&mut bus, m::RCC_BASE + reg::AHB1ENR, (1 << 21) | 1);
        write(&mut bus, m::RCC_BASE + reg::APB1ENR, 1 << 17);
        write(&mut bus, m::GPIOA_BASE, 0xa800_0080);
        write(&mut bus, m::GPIOA_BASE + 0x20, 7 << 12);
        write(&mut bus, m::USART2_BASE + 8, 10);
        write(&mut bus, m::USART2_BASE + 12, 0x2004);
        write(&mut bus, m::USART2_BASE + 20, 1 << 6);
        let stream = m::DMA1_BASE + 0x10 + 5 * 0x18;
        write(&mut bus, stream + 4, count);
        write(&mut bus, stream + 8, m::USART2_BASE + 4);
        write(&mut bus, stream + 12, m::SRAM_BASE);
        write(&mut bus, stream, 4 << 25 | 1 << 10 | 1);
        for byte in b"ABCD".iter().take(count as usize) {
            assert!(bus.push_rx_on_pin(PortId::A, 3, *byte as u16, Tick(0)));
        }
        bus.set_now(Tick(half_tick - 1));
        assert_eq!(read(&mut bus, m::DMA1_BASE + 4) & (1 << 10), 0);
        bus.set_now(Tick(half_tick));
        assert_ne!(read(&mut bus, m::DMA1_BASE + 4) & (1 << 10), 0);
    }
}

#[test]
fn bus_error_sets_teif_and_teie_irq() {
    // RM0383 §9.3.16: a transfer error requests the stream IRQ when TEIE is set.
    let mut bus = Stm32f411Bus::new(None);
    write(&mut bus, m::RCC_BASE + reg::AHB1ENR, 1 << 22);
    let stream = m::DMA2_BASE + 0x10;
    write(&mut bus, stream + 4, 1);
    write(&mut bus, stream + 8, 0x6000_0000);
    write(&mut bus, stream + 12, m::SRAM_BASE);
    write(&mut bus, stream, 2 << 6 | 1 << 2 | 1);
    assert_ne!(read(&mut bus, m::DMA2_BASE) & (1 << 3), 0);
    assert!(bus.dma_irq(1, 0));
}

#[test]
fn dma2_m2m_transfer_and_flags() {
    // RM0383 §9.3.6, §9.3.16: PAR sources M2M and completion disables EN.
    let mut bus = Stm32f411Bus::new(None);
    write(&mut bus, m::RCC_BASE + reg::AHB1ENR, 1 << 22);
    let base = m::DMA2_BASE;
    write(&mut bus, m::SRAM_BASE, 0x4433_2211);
    write(&mut bus, base + 0x14, 4);
    write(&mut bus, base + 0x18, m::SRAM_BASE);
    write(&mut bus, base + 0x1c, m::SRAM_BASE + 16);
    write(&mut bus, base + 0x10, 2 << 6 | 1 << 9 | 1 << 10 | 1);
    assert_eq!(read(&mut bus, m::SRAM_BASE + 16), 0x4433_2211);
    assert_eq!(read(&mut bus, base + 0x10) & 1, 0);
    assert_eq!(
        read(&mut bus, base) & ((1 << 4) | (1 << 5)),
        (1 << 4) | (1 << 5)
    );
    write(&mut bus, base + 8, (1 << 4) | (1 << 5));
    assert_eq!(read(&mut bus, base), 0);
}

#[test]
fn clock_gate_and_reset() {
    let mut bus = Stm32f411Bus::new(None);
    write(&mut bus, m::DMA1_BASE + 0x14, 8);
    assert_eq!(read(&mut bus, m::DMA1_BASE + 0x14), 0);
    write(&mut bus, m::RCC_BASE + reg::AHB1ENR, 1 << 21);
    write(&mut bus, m::DMA1_BASE + 0x14, 8);
    assert_eq!(read(&mut bus, m::DMA1_BASE + 0x14), 8);
    write(&mut bus, m::RCC_BASE + reg::AHB1RSTR, 1 << 21);
    assert_eq!(read(&mut bus, m::DMA1_BASE + 0x14), 0);
}

#[test]
fn stream_masks_en_gating_and_flag_positions() {
    // RM0383 §9.5.1–§9.5.6: status positions are irregular within each group of four.
    let mut bus = Stm32f411Bus::new(None);
    write(&mut bus, m::RCC_BASE + reg::AHB1ENR, 1 << 22);
    for stream in 0..8 {
        let base = m::DMA2_BASE;
        let st = base + 0x10 + 0x18 * stream;
        assert_eq!(read(&mut bus, st + 0x14), 0x21);
        write(&mut bus, st + 4, 2);
        write(&mut bus, st + 8, m::SRAM_BASE);
        write(&mut bus, st + 12, m::SRAM_BASE + 16);
        write(&mut bus, st, 2 << 6 | 1 << 9 | 1 << 10 | 1);
        let shift = [0, 6, 16, 22][(stream % 4) as usize];
        let status = base + if stream < 4 { 0 } else { 4 };
        assert_eq!(read(&mut bus, status) & (0x30 << shift), 0x30 << shift);
        write(&mut bus, status + 8, 0x30 << shift);
        assert_eq!(read(&mut bus, status) & (0x30 << shift), 0);
    }
    let st = m::DMA2_BASE + 0x10;
    write(&mut bus, st + 4, 4);
    write(&mut bus, st, 2 << 6 | 1); // no increments, completes immediately
    assert_eq!(read(&mut bus, st) & 1, 0);
}

#[test]
fn every_stream_flag_clears_only_its_w1c_bit() {
    // RM0383 §9.5.1–§9.5.4: FEIF/DMEIF/TEIF/HTIF/TCIF use bits 0/2/3/4/5.
    let mut bus = Stm32f411Bus::new(None);
    write(&mut bus, m::RCC_BASE + reg::AHB1ENR, (1 << 21) | (1 << 22));
    for controller in 0..2 {
        let base = if controller == 0 {
            m::DMA1_BASE
        } else {
            m::DMA2_BASE
        };
        for stream in 0..8 {
            for bit in [0, 2, 3, 4, 5] {
                bus.dma_mut(controller).set_flag(stream, 1 << bit);
                let shift = [0, 6, 16, 22][stream % 4];
                let status = base + if stream < 4 { 0 } else { 4 };
                let mask = 1 << (shift + bit);
                assert_ne!(read(&mut bus, status) & mask, 0);
                write(&mut bus, status + 8, mask);
                assert_eq!(read(&mut bus, status) & mask, 0);
                assert_eq!(read(&mut bus, status + 8), 0);
            }
        }
    }
}

#[test]
fn enabled_stream_latches_configuration_and_stale_flags_block_restart() {
    // RM0383 §9.3.17: rearming requires flag clear; the model leaves EN low on a stale flag.
    let mut bus = Stm32f411Bus::new(None);
    write(&mut bus, m::RCC_BASE + reg::AHB1ENR, 1 << 21);
    let st = m::DMA1_BASE + 0x10 + 6 * 0x18;
    write(&mut bus, st + 4, 5);
    write(&mut bus, st + 8, m::USART2_BASE + 4);
    write(&mut bus, st + 12, m::SRAM_BASE);
    write(&mut bus, st, 4 << 25 | 1 << 6 | 1 << 10 | 1);
    assert_eq!(read(&mut bus, st) & 1, 1);
    write(&mut bus, st + 4, 9);
    write(&mut bus, st + 8, m::SRAM_BASE + 100);
    write(&mut bus, st + 12, m::SRAM_BASE + 100);
    write(&mut bus, st, 4 << 25 | 1 << 9 | 1);
    assert_eq!(read(&mut bus, st + 4), 5);
    assert_eq!(read(&mut bus, st + 8), m::USART2_BASE + 4);
    assert_eq!(read(&mut bus, st + 12), m::SRAM_BASE);
    assert_eq!(read(&mut bus, st) & (1 << 9), 0);
    write(&mut bus, st, 0);
    assert_eq!(read(&mut bus, st + 4), 5);
    bus.dma_mut(0).set_flag(6, 1 << 5);
    write(&mut bus, st, 4 << 25 | 1 << 6 | 1 << 10 | 1);
    assert_eq!(read(&mut bus, st) & 1, 0);
    write(&mut bus, m::DMA1_BASE + 12, 1 << (16 + 5));
    write(&mut bus, st, 4 << 25 | 1 << 6 | 1 << 10 | 1);
    assert_eq!(read(&mut bus, st) & 1, 1);
}

#[test]
fn half_transfer_flag_without_interrupt_does_not_block_rearm() {
    let mut bus = Stm32f411Bus::new(None);
    write(&mut bus, m::RCC_BASE + reg::AHB1ENR, 1 << 22);
    let st = m::DMA2_BASE + 0x10;
    write(&mut bus, st + 4, 2);
    write(&mut bus, st + 8, m::ADC1_BASE + 0x4c);
    write(&mut bus, st + 12, m::SRAM_BASE + 16);
    bus.dma_mut(1).set_flag(0, 1 << 4);
    write(&mut bus, st, 1 << 10 | 1);
    assert_eq!(read(&mut bus, st) & 1, 1);
    write(&mut bus, st, 0);
    write(&mut bus, m::DMA2_BASE + 8, 1 << 4);
    bus.dma_mut(1).set_flag(0, 1 << 5);
    write(&mut bus, st, 1 << 10 | 1);
    assert_eq!(read(&mut bus, st) & 1, 0);
}

#[test]
fn dma2_m2m_overlap_is_item_order_and_bus_error_sets_teif() {
    // RM0383 §9.3.6/§9.3.16: transfers see prior writes, and a bad bus access stops the stream.
    let mut bus = Stm32f411Bus::new(None);
    write(&mut bus, m::RCC_BASE + reg::AHB1ENR, 1 << 22);
    write(&mut bus, m::SRAM_BASE, 0x0403_0201);
    let st = m::DMA2_BASE + 0x10;
    write(&mut bus, st + 4, 3);
    write(&mut bus, st + 8, m::SRAM_BASE);
    write(&mut bus, st + 12, m::SRAM_BASE + 1);
    write(&mut bus, st, 2 << 6 | 1 << 9 | 1 << 10 | 1);
    assert_eq!(read(&mut bus, m::SRAM_BASE), 0x0101_0101);
    write(&mut bus, m::DMA2_BASE + 8, 0x3d);
    write(&mut bus, st + 4, 1);
    write(&mut bus, st + 8, 0x6000_0000);
    write(&mut bus, st, 2 << 6 | 1);
    assert_eq!(read(&mut bus, m::DMA2_BASE) & (1 << 3), 1 << 3);
    assert_eq!(read(&mut bus, st) & 1, 0);
    write(&mut bus, m::DMA2_BASE + 8, 1 << 3);
    write(&mut bus, st + 8, m::SRAM_BASE + 1);
    write(&mut bus, st, 2 << 6 | 1 << 11 | 1 << 13 | 1);
    assert_eq!(read(&mut bus, m::DMA2_BASE) & (1 << 3), 1 << 3);
    assert_eq!(read(&mut bus, st) & 1, 0);
}

#[test]
fn usart2_tx_dma_refills_at_event_tick() {
    // RM0383 §9.3.4/§19.6.1: TCIF means DR accepted the last byte, before SR.TC.
    let mut bus = Stm32f411Bus::new(None);
    write(&mut bus, m::RCC_BASE + reg::AHB1ENR, (1 << 21) | 1);
    write(&mut bus, m::RCC_BASE + reg::APB1ENR, 1 << 17);
    write(&mut bus, m::GPIOA_BASE, 0xa800_0020);
    write(&mut bus, m::GPIOA_BASE + 0x20, 7 << 8);
    write(&mut bus, m::USART2_BASE + 8, 10);
    write(&mut bus, m::USART2_BASE + 12, 0x2008);
    bus.set_now(Tick(100)); // the existing USART model's enable preamble has finished
    write(&mut bus, m::USART2_BASE + 20, 1 << 7);
    bus.write8(&(), m::SRAM_BASE, b'A').unwrap();
    bus.write8(&(), m::SRAM_BASE + 1, b'B').unwrap();
    bus.write8(&(), m::SRAM_BASE + 2, b'C').unwrap();
    let st = m::DMA1_BASE + 0x10 + 6 * 0x18;
    write(&mut bus, st + 4, 3);
    write(&mut bus, st + 8, m::USART2_BASE + 4);
    write(&mut bus, st + 12, m::SRAM_BASE);
    write(&mut bus, st, 4 << 25 | 1 << 6 | 1 << 10 | 1);
    assert_eq!(read(&mut bus, st + 4), 1);
    // With an odd NDT=3, HTIF rises after ceil(3/2)=2 accepted items.
    assert_ne!(read(&mut bus, m::DMA1_BASE + 4) & (1 << 20), 0);
    write(&mut bus, m::USART2_BASE, !(1 << 6));
    assert_eq!(read(&mut bus, m::USART2_BASE) & (1 << 6), 0);
    bus.set_now(Tick(200));
    assert_eq!(read(&mut bus, st + 4), 0);
    assert_ne!(read(&mut bus, m::DMA1_BASE + 4) & (1 << 21), 0);
    assert_eq!(read(&mut bus, m::USART2_BASE) & (1 << 6), 0);
    bus.set_now(Tick(400));
    assert_eq!(read(&mut bus, m::USART2_BASE) & (1 << 6), 1 << 6);
    let frames = bus.take_tx_on_pin(PortId::A, 2);
    assert_eq!(
        frames.iter().map(|f| (f.data, f.end.0)).collect::<Vec<_>>(),
        [(b'A' as u16, 200), (b'B' as u16, 300), (b'C' as u16, 400)]
    );
}

#[test]
fn usart2_tx_circular_reloads_and_stays_enabled() {
    let mut bus = Stm32f411Bus::new(None);
    write(&mut bus, m::RCC_BASE + reg::AHB1ENR, (1 << 21) | 1);
    write(&mut bus, m::RCC_BASE + reg::APB1ENR, 1 << 17);
    write(&mut bus, m::GPIOA_BASE, 0xa800_0020);
    write(&mut bus, m::GPIOA_BASE + 0x20, 7 << 8);
    write(&mut bus, m::USART2_BASE + 8, 10);
    write(&mut bus, m::USART2_BASE + 12, 0x2008);
    bus.set_now(Tick(100));
    write(&mut bus, m::USART2_BASE + 20, 1 << 7);
    bus.write8(&(), m::SRAM_BASE, b'A').unwrap();
    bus.write8(&(), m::SRAM_BASE + 1, b'B').unwrap();
    let st = m::DMA1_BASE + 0x10 + 6 * 0x18;
    write(&mut bus, st + 4, 2);
    write(&mut bus, st + 8, m::USART2_BASE + 4);
    write(&mut bus, st + 12, m::SRAM_BASE);
    write(&mut bus, st, 4 << 25 | 1 << 6 | 1 << 8 | 1 << 10 | 1);
    assert_eq!(read(&mut bus, st + 4), 2);
    assert_eq!(read(&mut bus, st) & 1, 1);
    bus.set_now(Tick(500));
    let frames = bus.take_tx_on_pin(PortId::A, 2);
    assert_eq!(
        frames.iter().map(|f| f.data).collect::<Vec<_>>(),
        [b'A' as u16, b'B' as u16, b'A' as u16, b'B' as u16]
    );
    assert_eq!(
        frames.iter().map(|f| f.end.0).collect::<Vec<_>>(),
        [200, 300, 400, 500]
    );
    assert_eq!(read(&mut bus, st) & 1, 1);
}

#[test]
fn usart2_rx_dma_immediate_and_circular() {
    // RM0383 Table 27: USART2_RX is DMA1 stream 5/channel 4; RXNE is a level request.
    let mut bus = Stm32f411Bus::new(None);
    write(&mut bus, m::RCC_BASE + reg::AHB1ENR, (1 << 21) | 1);
    write(&mut bus, m::RCC_BASE + reg::APB1ENR, 1 << 17);
    write(&mut bus, m::GPIOA_BASE, 0xa800_0080);
    write(&mut bus, m::GPIOA_BASE + 0x20, 7 << 12);
    write(&mut bus, m::USART2_BASE + 12, 0x2004);
    write(&mut bus, m::USART2_BASE + 20, 1 << 6);
    assert!(bus.inject_rx_on_pin(PortId::A, 3, b'A' as u16, Tick(0)));
    let st = m::DMA1_BASE + 0x10 + 5 * 0x18;
    write(&mut bus, st + 4, 2);
    write(&mut bus, st + 8, m::USART2_BASE + 4);
    write(&mut bus, st + 12, m::SRAM_BASE);
    write(&mut bus, st, 4 << 25 | 1 << 10 | 1 << 8 | 1);
    assert_eq!(read(&mut bus, st + 4), 1);
    assert_eq!(read(&mut bus, m::USART2_BASE) & (1 << 5), 0);
    assert!(bus.inject_rx_on_pin(PortId::A, 3, b'B' as u16, Tick(0)));
    assert_eq!(read(&mut bus, st + 4), 2);
    assert_eq!(read(&mut bus, st) & 1, 1);
    assert_eq!(bus.read8(&(), m::SRAM_BASE).unwrap(), b'A');
    assert_eq!(bus.read8(&(), m::SRAM_BASE + 1).unwrap(), b'B');
    assert!(bus.inject_rx_on_pin(PortId::A, 3, b'C' as u16, Tick(0)));
    assert_eq!(read(&mut bus, st + 4), 1);
    assert_eq!(bus.read8(&(), m::SRAM_BASE).unwrap(), b'C');
    write(&mut bus, st, 4 << 25 | 1 << 10 | 1 << 8);
    assert_eq!(read(&mut bus, st + 4), 1);
    assert!(bus.inject_rx_on_pin(PortId::A, 3, b'D' as u16, Tick(0)));
    assert_eq!(read(&mut bus, st + 4), 1);
}

#[test]
fn circular_usart2_rx_rejects_non_dr_par_and_pinc() {
    for (par, pinc) in [(m::SRAM_BASE, false), (m::USART2_BASE + 4, true)] {
        let mut bus = Stm32f411Bus::new(None);
        write(&mut bus, m::RCC_BASE + reg::AHB1ENR, (1 << 21) | 1);
        write(&mut bus, m::RCC_BASE + reg::APB1ENR, 1 << 17);
        write(&mut bus, m::GPIOA_BASE, 0xa800_0080);
        write(&mut bus, m::GPIOA_BASE + 0x20, 7 << 12);
        write(&mut bus, m::USART2_BASE + 12, 0x2004);
        write(&mut bus, m::USART2_BASE + 20, 1 << 6);
        let st = m::DMA1_BASE + 0x10 + 5 * 0x18;
        write(&mut bus, st + 4, 1);
        write(&mut bus, st + 8, par);
        write(&mut bus, st + 12, m::SRAM_BASE + 16);
        write(&mut bus, st, 4 << 25 | 1 << 8 | (u32::from(pinc) << 9) | 1);
        assert!(bus.inject_rx_on_pin(PortId::A, 3, b'A' as u16, Tick(0)));
        assert_eq!(read(&mut bus, st + 4), 1);
        assert_eq!(bus.read8(&(), m::SRAM_BASE + 16).unwrap(), 0);
        assert_ne!(read(&mut bus, m::USART2_BASE) & (1 << 5), 0);
        assert_eq!(
            bus.take_unsupported().as_deref(),
            Some("unsupported: DMA peripheral address is not the request's data register")
        );
    }
}

#[test]
fn circular_usart2_tx_rejects_non_dr_par() {
    let (mut bus, st) = tx_setup(1);
    write(&mut bus, st + 8, m::SRAM_BASE + 16);
    write(&mut bus, st, 4 << 25 | 1 << 6 | 1 << 8 | 1);
    assert_eq!(read(&mut bus, st + 4), 1);
    assert!(bus.take_tx_on_pin(PortId::A, 2).is_empty());
    assert_eq!(
        bus.take_unsupported().as_deref(),
        Some("unsupported: DMA peripheral address is not the request's data register")
    );
}

#[test]
fn paced_rx_dma_services_each_frame_before_the_next_arrives() {
    // RM0383 §19.3.3: RXNE must be drained at each event tick to avoid an artificial ORE.
    let mut bus = Stm32f411Bus::new(None);
    write(&mut bus, m::RCC_BASE + reg::AHB1ENR, (1 << 21) | 1);
    write(&mut bus, m::RCC_BASE + reg::APB1ENR, 1 << 17);
    write(&mut bus, m::GPIOA_BASE, 0xa800_0080);
    write(&mut bus, m::GPIOA_BASE + 0x20, 7 << 12);
    write(&mut bus, m::USART2_BASE + 8, 10);
    write(&mut bus, m::USART2_BASE + 12, 0x2004);
    write(&mut bus, m::USART2_BASE + 20, 1 << 6);
    let st = m::DMA1_BASE + 0x10 + 5 * 0x18;
    write(&mut bus, st + 4, 2);
    write(&mut bus, st + 8, m::USART2_BASE + 4);
    write(&mut bus, st + 12, m::SRAM_BASE);
    write(&mut bus, st, 4 << 25 | 1 << 10 | 1);
    assert!(bus.push_rx_on_pin(PortId::A, 3, b'A' as u16, Tick(0)));
    assert!(bus.push_rx_on_pin(PortId::A, 3, b'B' as u16, Tick(0)));
    bus.set_now(Tick(200));
    assert_eq!(read(&mut bus, st + 4), 0);
    assert_eq!(bus.read8(&(), m::SRAM_BASE).unwrap(), b'A');
    assert_eq!(bus.read8(&(), m::SRAM_BASE + 1).unwrap(), b'B');
    assert_eq!(read(&mut bus, m::USART2_BASE) & (1 << 3), 0);
}

#[test]
fn double_buffer_rx_toggles_ct_at_each_completion() {
    // RM0383 §9.3.10: the inactive memory address may be updated while EN remains set.
    let mut bus = Stm32f411Bus::new(None);
    write(&mut bus, m::RCC_BASE + reg::AHB1ENR, (1 << 21) | 1);
    write(&mut bus, m::RCC_BASE + reg::APB1ENR, 1 << 17);
    write(&mut bus, m::GPIOA_BASE, 0xa800_0080);
    write(&mut bus, m::GPIOA_BASE + 0x20, 7 << 12);
    write(&mut bus, m::USART2_BASE + 12, 0x2004);
    write(&mut bus, m::USART2_BASE + 20, 1 << 6);
    let st = m::DMA1_BASE + 0x10 + 5 * 0x18;
    write(&mut bus, st + 4, 1);
    write(&mut bus, st + 8, m::USART2_BASE + 4);
    write(&mut bus, st + 12, m::SRAM_BASE);
    write(&mut bus, st + 16, m::SRAM_BASE + 4);
    write(&mut bus, st, 4 << 25 | 1 << 18 | 1);
    assert!(bus.inject_rx_on_pin(PortId::A, 3, b'A' as u16, Tick(0)));
    assert_eq!(read(&mut bus, st) & (1 << 19), 1 << 19);
    assert_eq!(read(&mut bus, st + 4), 1);
    write(&mut bus, st + 12, m::SRAM_BASE + 8);
    assert!(bus.inject_rx_on_pin(PortId::A, 3, b'B' as u16, Tick(0)));
    assert_eq!(read(&mut bus, st) & (1 << 19), 0);
    assert_eq!(bus.read8(&(), m::SRAM_BASE + 4).unwrap(), b'B');
    assert!(bus.inject_rx_on_pin(PortId::A, 3, b'C' as u16, Tick(0)));
    assert_eq!(bus.read8(&(), m::SRAM_BASE + 8).unwrap(), b'C');
}

#[test]
fn every_dma_irq_reaches_nvic_at_instruction_boundary() {
    // RM0383 Table 37 assigns discontinuous IRQ positions to stream 7 and DMA2 streams 5–7.
    let mut sys = Stm32f411System::new(None);
    let mut image = [0xff; 0x48];
    image[..4].copy_from_slice(&0x2002_0000u32.to_le_bytes());
    image[4..8].copy_from_slice(&0x0800_0041u32.to_le_bytes());
    image[0x40..0x42].copy_from_slice(&0xe7feu16.to_le_bytes());
    sys.bus_mut().load_flash(0, &image);
    sys.reset().unwrap();
    sys.cpu_write32(m::RCC_BASE + reg::AHB1ENR, (1 << 21) | (1 << 22))
        .unwrap();
    for controller in 0..2 {
        let mut dma = sys.bus_mut().dma_mut(controller);
        for stream in 0..8 {
            dma.streams[stream].cr = 1 << 4;
            dma.set_flag(stream, 1 << 5);
        }
    }
    assert!(sys.step_one());
    let snapshot = sys.snapshot();
    for irq in [
        11, 12, 13, 14, 15, 16, 17, 47, 56, 57, 58, 59, 60, 68, 69, 70,
    ] {
        assert_ne!(
            snapshot.scs.nvic_pending[irq / 32] & (1 << (irq % 32)),
            0,
            "IRQ {irq}"
        );
    }
}

#[test]
fn dma_m2m_overwriting_sram_code_is_visible_on_decode_cache_hit() {
    let mut sys = Stm32f411System::new(None);
    let mut image = [0xff; 8];
    image[..4].copy_from_slice(&0x2002_0000u32.to_le_bytes());
    image[4..8].copy_from_slice(&0x2000_0001u32.to_le_bytes());
    sys.bus_mut().load_flash(0, &image);
    sys.reset().unwrap();
    sys.bus_mut().load_sram(0, &0x2001u16.to_le_bytes());
    sys.bus_mut().load_sram(16, &0x2002u16.to_le_bytes());
    assert!(sys.step_one());
    assert_eq!(sys.cpu().r[0], 1);
    write(sys.bus_mut(), m::RCC_BASE + reg::AHB1ENR, 1 << 22);
    let st = m::DMA2_BASE + 0x10;
    write(sys.bus_mut(), st + 4, 1);
    write(sys.bus_mut(), st + 8, m::SRAM_BASE + 16);
    write(sys.bus_mut(), st + 12, m::SRAM_BASE);
    write(sys.bus_mut(), st, 2 << 6 | 1 << 11 | 1 << 13 | 1);
    sys.cpu_mut().set_pc(m::SRAM_BASE);
    assert!(sys.step_one());
    assert_eq!(sys.cpu().r[0], 2);
}

fn dma_tx_machine() -> Stm32f411System {
    let mut sys = Stm32f411System::new(None);
    let mut image = [0xff; 0x44];
    image[..4].copy_from_slice(&0x2002_0000u32.to_le_bytes());
    image[4..8].copy_from_slice(&0x0800_0041u32.to_le_bytes());
    image[0x40..0x42].copy_from_slice(&0xe7feu16.to_le_bytes());
    sys.bus_mut().load_flash(0, &image);
    sys.reset().unwrap();
    sys.cpu_write32(m::RCC_BASE + reg::AHB1ENR, (1 << 21) | 1)
        .unwrap();
    sys.cpu_write32(m::RCC_BASE + reg::APB1ENR, 1 << 17)
        .unwrap();
    sys.cpu_write32(m::GPIOA_BASE, 0xa800_0020).unwrap();
    sys.cpu_write32(m::GPIOA_BASE + 0x20, 7 << 8).unwrap();
    sys.cpu_write32(m::USART2_BASE + 8, 10).unwrap();
    sys.cpu_write32(m::USART2_BASE + 12, 0x2008).unwrap();
    sys.cpu_write32(m::USART2_BASE + 20, 1 << 7).unwrap();
    for (i, byte) in b"ABC".iter().enumerate() {
        sys.bus_mut()
            .write8(&(), m::SRAM_BASE + i as u32, *byte)
            .unwrap();
    }
    let st = m::DMA1_BASE + 0x10 + 6 * 0x18;
    sys.cpu_write32(st + 4, 3).unwrap();
    sys.cpu_write32(st + 8, m::USART2_BASE + 4).unwrap();
    sys.cpu_write32(st + 12, m::SRAM_BASE).unwrap();
    sys.cpu_write32(st, 4 << 25 | 1 << 6 | 1 << 10 | 1).unwrap();
    sys
}

#[test]
fn dma_tx_run_until_partitions_match_step_one() {
    let mut stepped = dma_tx_machine();
    while stepped.current_tick() < Tick(500) {
        assert!(stepped.step_one());
    }
    let expected = stepped.snapshot();
    let frames = stepped.bus_mut().take_tx_on_pin(PortId::A, 2);
    for chunk in [1, 2, 7, 31, 99, 500] {
        let mut sys = dma_tx_machine();
        while sys.current_tick() < Tick(500) {
            sys.run_until(Tick((sys.current_tick().0 + chunk).min(500)));
        }
        assert_eq!(sys.snapshot(), expected, "chunk={chunk}");
        assert_eq!(
            sys.bus_mut().take_tx_on_pin(PortId::A, 2),
            frames,
            "chunk={chunk}"
        );
    }
}

fn dma_irq_machine(elf: &[u8]) -> Stm32f411System {
    let mut sys = Stm32f411System::new(None);
    sys.load_elf(elf).unwrap();
    sys
}

fn dma_irq_sample(sys: &mut Stm32f411System) -> ([u32; 3], [u32; 3]) {
    let counts = [0, 4, 8].map(|offset| read(sys.bus_mut(), m::SRAM_BASE + offset));
    let ticks = [12, 16, 20].map(|offset| read(sys.bus_mut(), m::SRAM_BASE + offset));
    (counts, ticks)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(24))]
    #[test]
    fn dma_irq_run_until_arbitrary_partitions_match_step_one(
        chunks in prop::collection::vec(1u64..1001, 1..12)
    ) {
        static ELF: std::sync::OnceLock<Option<Vec<u8>>> = std::sync::OnceLock::new();
        let Some(elf) = ELF.get_or_init(|| mimop_testkit::firmware::build_m4_asm(env!("CARGO_MANIFEST_DIR"), "dma_demo")) else { return Ok(()); };
        let mut stepped = dma_irq_machine(elf);
        let first_handler = read(stepped.bus_mut(), m::FLASH_BASE + 4 * (16 + 56)) & !1;
        let mut entry_tick = None;
        while stepped.current_tick() < Tick(5_000) {
            prop_assert!(stepped.step_one());
            if entry_tick.is_none() && (first_handler..first_handler + 4).contains(&stepped.cpu().pc()) {
                entry_tick = Some(stepped.current_tick().0 - 1);
            }
        }
        let expected = stepped.snapshot();
        let (counts, samples) = dma_irq_sample(&mut stepped);
        prop_assert_eq!(counts, [1, 1, 1]);
        prop_assert!(entry_tick.is_some());
        prop_assert!(samples[0] != 0);
        let mut batched = dma_irq_machine(elf);
        let mut part = 0;
        while batched.current_tick() < Tick(5_000) {
            let end = (batched.current_tick().0 + chunks[part % chunks.len()]).min(5_000);
            batched.run_until(Tick(end));
            prop_assert!(!batched.is_halted());
            part += 1;
        }
        prop_assert_eq!(batched.snapshot(), expected);
        prop_assert_eq!(dma_irq_sample(&mut batched), (counts, samples));
        // CVR was sampled a fixed number of handler instructions after the observed entry.
        prop_assert_eq!(entry_tick.unwrap(), 51);
        prop_assert_eq!(samples[0], 0x00ff_ffec);
    }
}

#[test]
fn unsupported_modes_and_narrow_dma_registers_halt() {
    // RM0383 §9.5 requires word transfers on the AHB programming port.
    let mut bus = Stm32f411Bus::new(None);
    write(&mut bus, m::RCC_BASE + reg::AHB1ENR, (1 << 21) | (1 << 22));
    bus.write8(&(), m::DMA2_BASE + 0x14, 0x34).unwrap();
    assert!(bus.take_unsupported().unwrap().contains("word"));
    bus.read16(&(), m::DMA2_BASE + 0x14).unwrap();
    assert!(bus.take_unsupported().unwrap().contains("word"));
    assert_eq!(read(&mut bus, m::DMA2_BASE + 0x14), 0);
    for (controller, cr, reason) in [
        (0, 2 << 6, "unsupported: DMA1 memory-to-memory"),
        (1, 1 << 5, "unsupported: DMA PFCTRL"),
        (1, 1 << 21, "unsupported: DMA burst"),
        (1, 1 << 15, "unsupported: DMA PINCOS"),
        (1, 1 << 13, "unsupported: DMA FIFO packing"),
        (1, 3 << 6, "unsupported: DMA reserved direction"),
        (
            1,
            0,
            "unsupported: DMA peripheral address is not the request's data register",
        ),
    ] {
        let base = if controller == 0 {
            m::DMA1_BASE
        } else {
            m::DMA2_BASE
        };
        write(&mut bus, base + 0x10, 0);
        write(&mut bus, base + 8, 0x3d);
        write(&mut bus, base + 0x14, 1);
        write(&mut bus, base + 0x24, 1 << 2);
        write(&mut bus, base + 0x10, cr | 1);
        assert_eq!(bus.take_unsupported().as_deref(), Some(reason));
        write(&mut bus, base + 0x10, 0);
    }
}

proptest! {
    #[test]
    fn random_dma_register_writes_keep_reserved_status_clear(
        writes in prop::collection::vec((0u32..0xd0, any::<u32>(), any::<u32>()), 0..100)
    ) {
        let mut dma = mimop_stm32f4::dma::Dma::new();
        for (offset, value, lanes) in writes {
            dma.write(offset & !3, value, lanes);
            prop_assert_eq!(dma.read(0) & !0x0f7d_0f7d, 0);
            prop_assert_eq!(dma.read(4) & !0x0f7d_0f7d, 0);
        }
    }

    #[test]
    fn random_m2m_matches_ordered_item_copy(
        width_log in 0u32..3,
        count in 1u32..17,
        source_increment in any::<bool>(),
        destination_increment in any::<bool>(),
        overlap in 0u32..6,
        seed in any::<u32>(),
    ) {
        // RM0383 §9.3.6: each item reads the bus after the preceding item writes it.
        let width = 1usize << width_log;
        let source = 32usize;
        let destination = source + overlap as usize * width;
        let mut reference = [0u8; 160];
        for (i, byte) in reference.iter_mut().enumerate() {
            *byte = (seed as u8).wrapping_add((i as u8).wrapping_mul(17));
        }
        let mut bus = Stm32f411Bus::new(None);
        write(&mut bus, m::RCC_BASE + reg::AHB1ENR, 1 << 22);
        for (i, byte) in reference.iter().enumerate() {
            bus.write8(&(), m::SRAM_BASE + i as u32, *byte).unwrap();
        }
        for i in 0..count as usize {
            let src = source + if source_increment { i * width } else { 0 };
            let dst = destination + if destination_increment { i * width } else { 0 };
            let item = reference[src..src + width].to_vec();
            reference[dst..dst + width].copy_from_slice(&item);
        }
        let st = m::DMA2_BASE + 0x10;
        write(&mut bus, st + 4, count);
        write(&mut bus, st + 8, m::SRAM_BASE + source as u32);
        write(&mut bus, st + 12, m::SRAM_BASE + destination as u32);
        let cr = 2 << 6 | width_log << 11 | width_log << 13
            | (u32::from(source_increment) << 9) | (u32::from(destination_increment) << 10) | 1;
        write(&mut bus, st, cr);
        for (i, expected) in reference.iter().enumerate() {
            prop_assert_eq!(bus.read8(&(), m::SRAM_BASE + i as u32).unwrap(), *expected);
        }
    }
}

#[test]
fn gated_usart_raises_no_dma_request() {
    // RM0383 §6.3.11: a USART whose APB clock is off performs no transfers,
    // so its TXE level cannot request DMA. A circular TX stream would
    // otherwise reload forever against writes the gated USART ignores.
    let (mut bus, stream) = tx_setup(2);
    write(&mut bus, m::RCC_BASE + reg::APB1ENR, 0);
    write(&mut bus, stream, 4 << 25 | 1 << 6 | 1 << 8 | 1 << 10 | 1);
    assert_eq!(read(&mut bus, stream + 4), 2);
    bus.set_now(Tick(1_000));
    assert!(bus.take_tx_on_pin(PortId::A, 2).is_empty());
    write(&mut bus, m::RCC_BASE + reg::APB1ENR, 1 << 17);
    bus.set_now(Tick(1_200));
    assert_eq!(bus.take_tx_on_pin(PortId::A, 2).len(), 2);
}

// RM0383 §§2.1.7, 9.3.6, 19.6. A DMA2 byte write reaches both BRR bytes.
#[test]
fn dma2_byte_to_apb() {
    let mut bus = Stm32f411Bus::new(None);
    write(&mut bus, m::RCC_BASE + reg::AHB1ENR, 1 << 22);
    write(&mut bus, m::RCC_BASE + reg::APB1ENR, 1 << 17);
    let brr = m::USART2_BASE + 8;
    write(&mut bus, m::SRAM_BASE, 0x35);
    write(&mut bus, m::DMA2_BASE + 0x14, 1);
    write(&mut bus, m::DMA2_BASE + 0x18, m::SRAM_BASE);
    write(&mut bus, m::DMA2_BASE + 0x1c, brr);
    write(&mut bus, m::DMA2_BASE + 0x10, 2 << 6 | 1);
    assert_eq!(read(&mut bus, brr), 0x3535);
}
