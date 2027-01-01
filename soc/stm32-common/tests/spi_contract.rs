mod spi_common;
use mimop::time::Tick;
use mimop_stm32_common::ip::spi::{Spi, SpiBus, SpiV1Capabilities, bit::*, reg::*};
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
    impl SpiBus for Wire {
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
fn ti_mode_enabled() {
    let mut spi = Spi::with_instance(SpiV1Capabilities::F446_SPI4);
    spi.write(CR2, CR2_FRF, CR2_FRF, Tick(0));
    assert_eq!(spi.unsupported(), None);
    spi.write(CR1, MASTER, !0, Tick(0));
    assert_eq!(spi.unsupported(), None);
}

// RM0383 §20.3, RM0008 §25.3. A selected slave shifts only on external clocks.
#[test]
fn slave_selection_and_receive_clock() {
    let mut s = Spi::new();
    let t = Tick(0);
    s.write(CR1, CR1_SPE | CR1_SSM | CR1_SSI, !0, t);
    s.write(DR, 0x34, !0, t);
    assert_eq!(s.slave_frame(0x56, 8), None);
    s.write(CR1, CR1_SPE | CR1_SSM, !0, t);
    assert_eq!(s.slave_frame(0x56, 8), Some(0x34));
    assert_eq!(s.read(DR, t), 0x56);
    s.reset();
    s.write(CR1, spi_common::MASTER | CR1_RXONLY, !0, t);
    assert_eq!(s.next_event(), Some(Tick(16)));
    s.sync(Tick(16), &mut spi_common::loopback());
    assert_ne!(s.read(SR, t) & SR_RXNE, 0);
    assert_eq!(s.next_event(), Some(Tick(32)));
}

// RM0383 §20.3.9. CRC-8 polynomial x^8 + x^2 + x + 1.
#[test]
fn crcnext_after_dr() {
    let mut s = Spi::new();
    let t = Tick(0);
    s.write(CR1, spi_common::MASTER | CR1_CRCEN, !0, t);
    s.write(DR, 1, !0, t);
    s.write(CR1, CR1_CRCNEXT, CR1_CRCNEXT, t);
    let mut port = spi_common::loopback();
    s.sync(Tick(16), &mut port);
    assert_eq!(s.read(DR, t), 1);
    assert_eq!(s.read(TXCRCR, t), 7);
    s.sync(Tick(32), &mut port);
    assert_eq!(s.read(DR, t), 7);
    assert_eq!(s.read(SR, t) & SR_CRCERR, 0);
}

// RM0383 §20.3.10. An external select faults a master only with NSS as input.
#[test]
fn hardware_select_fault_and_ti_sync() {
    let mut s = Spi::new();
    let t = Tick(0);
    s.write(CR1, CR1_SPE | CR1_MSTR, !0, t);
    s.slave_frame(0, 8);
    assert_ne!(s.read(SR, t) & SR_MODF, 0);
    s.write(CR2, CR2_FRF | CR2_ERRIE, !0, t);
    s.write(CR1, CR1_SPE | CR1_SSI | CR1_SSM, !0, t);
    s.slave_frame(0, 4);
    assert!(s.irq_line());
    assert_ne!(s.read(SR, t) & SR_FRE, 0);
    assert!(!s.irq_line());
}

// RM0383 §20.3, Figures 195–198 and 207. An NSS pulse precedes the MSB.
#[test]
fn ti_wired_edges() {
    let (mut m, mut s) = (Spi::new(), Spi::new());
    for (ip, role) in [(&mut m, CR1_MSTR), (&mut s, 0)] {
        ip.write(CR2, CR2_FRF | CR2_ERRIE, !0, Tick(0));
        ip.write(
            CR1,
            CR1_SPE | CR1_CPOL | CR1_SSM | CR1_SSI | role,
            !0,
            Tick(0),
        );
    }
    m.bind_master([Some(0), Some(1), Some(2), Some(3)], true, |_| None);
    m.write(DR, 0xa5, !0, Tick(0));
    s.write(DR, 0x43, !0, Tick(0));
    for edge in 1..=18 {
        assert_eq!(m.next_event(), Some(Tick(edge)));
        m.sync_wired(Tick(edge), &mut s);
        let mut levels = [None; 4];
        m.publish_master(|k, v| levels[k as usize] = v);
        assert_eq!(levels[0], Some(edge <= 2));
        assert_eq!(levels[1], Some(edge % 2 == 1));
        assert_eq!(s.read(SR, Tick(edge)) & SR_RXNE, u32::from(edge == 18));
    }
    assert_eq!(s.read(DR, Tick(18)), 0xa5);
    assert_eq!(m.read(DR, Tick(18)), 0x43);
    for sync in [true, false, true] {
        s.slave_pads(sync, true, false);
        s.slave_pads(sync, false, false);
    }
    assert!(s.irq_line());
    assert_ne!(s.read(SR, Tick(24)) & SR_FRE, 0);
    assert!(!s.irq_line());
}
