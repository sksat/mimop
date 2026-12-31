use mimop::board::Board;
use mimop::board::BoardInput;
#[test]
fn uart0_double_buffer_idle_and_dma_reply() {
    use mimop::time::Tick;
    use mimop_nucleo_h753zi::NucleoH753zi;
    let mut b = NucleoH753zi::new();
    let s = b.soc_mut();
    s.bus_mut()
        .load_flash(0, &[0, 0, 1, 32, 9, 0, 0, 8, 0xfe, 0xe7]);
    s.reset().unwrap();
    const RX: u32 = 0x4002_0010;
    const TX: u32 = RX + 24;
    const U: u32 = 0x4000_4800;
    const BUF: u32 = 0x3000_0000;
    // RM0433 Table 124. USART3 RX/TX on DMA1 streams 0/1, PD9/PD8 AF7.
    for (a, v) in [
        (0x580244e0, 8),
        (0x580244e8, 1 << 18),
        (0x580244d8, 1),
        (0x58020c00, 0xa0000),
        (0x58020c24, 0x77),
        (U + 12, 100),
        (U + 8, 192),
        (U, 29),
        (0x40020800, 45),
        (0x40020804, 46),
        (RX + 4, 4),
        (RX + 8, U + 36),
        (RX + 12, BUF),
        (RX + 16, BUF + 4),
        (RX, (1 << 18) | 0x501),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    for byte in *b"abcdef" {
        assert!(b.push_uart_rx_paced(0, byte).is_accepted());
    }
    b.run_until(Tick(6500));
    let s = b.soc_mut();
    assert_eq!(s.peek(BUF, 4), Some(u32::from_le_bytes(*b"abcd")));
    assert_eq!(s.peek(BUF + 4, 2), Some(0x6665));
    assert_ne!(s.cpu_read32(RX).unwrap() & (1 << 19), 0);
    assert_eq!(s.cpu_read32(RX + 4), Ok(2));
    assert_eq!(s.cpu_read32(U + 28).unwrap() & 16, 0);
    b.run_until(Tick(7100));
    let s = b.soc_mut();
    assert_ne!(s.cpu_read32(U + 28).unwrap() & 16, 0);
    s.cpu_write32(U + 32, 16).unwrap();
    assert_eq!(s.cpu_read32(U + 28).unwrap() & 16, 0);
    for (a, v) in [(TX + 4, 6), (TX + 8, U + 40), (TX + 12, BUF), (TX, 0x441)] {
        s.cpu_write32(a, v).unwrap();
    }
    b.run_until(Tick(14000));
    assert_eq!(b.drain_uart_tx(0), b"abcdef");
}

use mimop::board::BoardSignals as _;

// RM0433 §50.5. TSIZE counts data only. BDMA must never see the CRC frame.
#[test]
fn spi6_slave_bdma_crc() {
    use mimop::{board_io::SpiTransfer, time::Tick};
    use mimop_nucleo_h753zi::NucleoH753zi;
    use mimop_stm32h743::{memory_map::*, spi::bit::*};
    let mut b = NucleoH753zi::new();
    let s = b.soc_mut();
    s.bus_mut()
        .load_flash(0, &[0, 0, 1, 32, 9, 0, 0, 8, 0xfe, 0xe7]);
    s.reset().unwrap();
    let spi = SPI6_BASE;
    for (a, v) in [
        (RCC_BASE + 0xf4, 1 << 5),
        (RCC_BASE + 0xe0, 1 << 21),
        (SRAM4_BASE, 1),
        (DMAMUX2_BASE, 11),
        (DMAMUX2_BASE + 4, 12),
        (BDMA_BASE + 12, 1),
        (BDMA_BASE + 16, spi + 48),
        (BDMA_BASE + 20, SRAM4_BASE + 4),
        (BDMA_BASE + 8, 129),
        (BDMA_BASE + 32, 1),
        (BDMA_BASE + 36, spi + 32),
        (BDMA_BASE + 40, SRAM4_BASE),
        (BDMA_BASE + 28, 145),
        (spi + 8, 0x7c007 | CFG1_CRCEN),
        (spi + 4, 1),
        (spi, 1),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    b.run_until(Tick(50));
    b.spi_transfer(SpiTransfer {
        bus: 6,
        hz: 1_000_000,
        words: vec![1, 7],
    })
    .unwrap();
    b.run_until(Tick(2000));
    assert_eq!(b.take_spi_result().unwrap().words, [Some(1), Some(7)]);
    let s = b.soc_mut();
    assert_eq!(s.cpu_read32(SRAM4_BASE + 4).unwrap(), 1);
    assert_eq!(
        s.cpu_read32(spi + 20).unwrap() & (SR_EOT | SR_CRCE | SR_OVR | SR_UDR),
        SR_EOT
    );
}
