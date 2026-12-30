mod spi_common;
use mimop_core::time::Tick;
use mimop_stm32_common::ip::spi::{Spi, SpiPeer, SpiV1Capabilities, bit::*, reg::*};
use spi_common::MASTER;
#[test]
fn frame_timing_and_irq_after_restore() {
    spi_common::frame_timing_and_irq_after_restore(Spi::new())
}

#[test]
fn gate_or_spe_clear_finishes_only_active_frame() {
    spi_common::gate_or_spe_clear_finishes_only_active_frame(Spi::new())
}

#[test]
fn mode_fault_clears_on_sr_then_cr1() {
    spi_common::mode_fault_clears_on_sr_then_cr1(Spi::new())
}

#[test]
fn overrun_preserves_oldest_until_dr_then_sr() {
    spi_common::overrun_preserves_oldest_until_dr_then_sr(Spi::new())
}

#[test]
fn unsupported_modes() {
    spi_common::unsupported_modes(Spi::new())
}

#[test]
fn wire_order_and_pending_buffer() {
    struct Wire;
    impl SpiPeer for Wire {
        fn exchange(&mut self, mosi: u16, bits: u8) -> u16 {
            assert_eq!((mosi, bits), (0x8000, 16));
            2
        }
    }
    let mut spi = Spi::new();
    spi.write(CR1, MASTER | CR1_DFF | CR1_LSBFIRST, !0, Tick(0));
    spi.write(DR, 1, !0, Tick(0));
    spi.write(DR, 2, !0, Tick(0));
    assert_eq!(spi.read(SR, Tick(0)), SR_BSY);
    spi.write(CR1, MASTER, !0, Tick(1));
    assert_eq!(spi.next_event(), Some(Tick(32)));
    spi.sync(Tick(32), &mut Wire);
    assert_eq!(spi.read(DR, Tick(32)), 0x4000);
    assert_eq!(spi.next_event(), Some(Tick(48)));
}

#[test]
fn hal_register_transaction() {
    spi_common::register_transaction(Spi::new());
}

#[test]
fn absent_i2s_ignores_writes_and_frf_depends_on_family() {
    for caps in [
        SpiV1Capabilities::F103,
        SpiV1Capabilities::F446_SPI4,
        SpiV1Capabilities::I2S,
    ] {
        let mut spi = Spi::with_instance(caps);
        spi.write(CR2, CR2_FRF, !0, Tick(0));
        assert_eq!(spi.read(CR2, Tick(0)), if caps.frf { CR2_FRF } else { 0 });
        for offset in [I2SCFGR, I2SPR] {
            spi.write(offset, !0, !0, Tick(0));
            assert_eq!(spi.read(offset, Tick(0)) != 0, caps.i2s);
        }
        assert_eq!(spi.unsupported().is_some(), caps.i2s);
        spi.reset();
        assert_eq!(spi.read(I2SPR, Tick(0)), if caps.i2s { 2 } else { 0 });
    }
}

#[test]
fn dma_services_rx_before_refilling_tx_without_a_busy_gap() {
    let mut spi = Spi::new();
    let mut port = spi_common::loopback();
    spi.write(CR2, CR2_TXDMAEN | CR2_RXDMAEN, !0, Tick(0));
    spi.write(CR1, MASTER, !0, Tick(0));
    for byte in [1, 2] {
        assert!(spi.tx_dma_request() && !spi.rx_dma_request());
        spi.write(DR, byte, 0xff, Tick(0));
    }
    assert!(!spi.tx_dma_request());
    for (end, byte) in [(16, 1), (32, 2), (48, 3)] {
        spi.sync(Tick(end - 1), &mut port);
        assert_ne!(spi.read(SR, Tick(end - 1)) & SR_BSY, 0);
        assert!(!spi.rx_dma_request());
        let now = Tick(end);
        spi.sync(now, &mut port);
        assert!(spi.rx_dma_request() && spi.tx_dma_request());
        assert_eq!(spi.read(SR, now) & SR_BSY != 0, byte != 3);
        assert_eq!(spi.read(DR, now), byte);
        assert!(!spi.rx_dma_request());
        if byte == 1 {
            spi.write(DR, 3, 0xff, now);
            assert!(!spi.tx_dma_request());
        }
    }
}

#[test]
fn ti_mode_requires_halt_when_enabled() {
    let mut spi = Spi::with_instance(SpiV1Capabilities::F446_SPI4);
    spi.write(CR2, CR2_FRF, CR2_FRF, Tick(0));
    assert_eq!(spi.unsupported(), None);
    spi.write(CR1, MASTER, !0, Tick(0));
    assert_eq!(spi.unsupported(), Some("SPI TI mode"));
}
