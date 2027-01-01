use mimop::components::spi_target::{SpiComponent, SpiPort};
use mimop::{state::RestoreState, time::Tick};
use mimop_stm32_common::ip::spi::{Controller, Generation, bit::*, reg::*};

pub const MASTER: u32 = CR1_MSTR | CR1_SSM | CR1_SSI | CR1_SPE;
use mimop_stm32_common::ip::spi_v2::bit::{
    CR2_DS_8BIT, CR2_DS_MASK, CR2_FRXTH, CR2_LDMARX, CR2_LDMATX,
};
pub fn loopback() -> SpiPort {
    let mut port = SpiPort::default();
    port.attach(SpiComponent::Loopback, None);
    port
}

pub fn frame_timing_and_irq_after_restore<
    I: Generation + serde::Serialize + serde::de::DeserializeOwned,
>(
    mut spi: Controller<I>,
) {
    let mut port = loopback();
    for (br, div) in [(0, 1), (3, 2), (7, 4)] {
        spi.reset();
        let now = Tick(3);
        assert_eq!(spi.read(SR, now), SR_TXE);
        assert_eq!(spi.read(CRCPR, now), 7);
        spi.set_apb_divider(div, now);
        spi.write(CR2, 0xffff, 0xff00, now);
        assert_eq!(
            spi.read(CR2, now),
            if I::FIFO {
                CR2_DS_MASK | CR2_FRXTH | CR2_LDMATX | CR2_LDMARX
            } else {
                0
            }
        );
        let cfg = if I::FIFO { CR2_DS_8BIT | CR2_FRXTH } else { 0 };
        spi.write(CR2, cfg | CR2_TXEIE | CR2_TXDMAEN | CR2_RXDMAEN, !0, now);
        assert!(spi.irq_line() && spi.tx_dma_request() && !spi.rx_dma_request());
        spi.write(
            CR1,
            MASTER | CR1_CPOL | CR1_CPHA | (br << CR1_BR_SHIFT),
            !0,
            now,
        );
        spi.write(CR2, cfg | CR2_RXNEIE | CR2_TXDMAEN | CR2_RXDMAEN, !0, now);
        assert_eq!(spi.read(SR, now) & SR_TXE, SR_TXE);
        spi.write(DR, 0x5a, 0xff, now);
        let end = Tick(3 + 8 * (2 << br) * div as u64);
        assert_eq!(spi.next_event(), Some(end));
        spi.sync(Tick(end.0 - 1), &mut port);
        assert_eq!(spi.read(SR, Tick(end.0 - 1)), SR_BSY | SR_TXE);
        assert!(!spi.irq_line());
        let json = serde_json::to_string(&spi).unwrap();
        let mut restored: Controller<I> = serde_json::from_str(&json).unwrap();
        restored.validate_restored().unwrap();
        restored.rebuild_caches();
        let mut damaged = serde_json::to_value(&spi).unwrap();
        damaged["active"]["Spi"]["bits"] = 0.into();
        let invalid: Controller<I> = serde_json::from_value(damaged).unwrap();
        assert!(invalid.validate_restored().is_err());
        for spi in [&mut spi, &mut restored] {
            spi.sync(end, &mut port);
            assert_eq!(
                spi.read(SR, end) & (SR_TXE | SR_RXNE | SR_BSY),
                SR_TXE | SR_RXNE
            );
            assert!(spi.irq_line() && spi.rx_dma_request());
            assert_eq!(spi.read_lanes(DR, 0xff, end), 0x5a);
            assert!(!spi.rx_dma_request() && !spi.irq_line());
        }
    }
}

pub fn gate_or_spe_clear_finishes_only_active_frame<I: Generation>(mut spi: Controller<I>) {
    let mut port = loopback();
    spi.set_apb_divider(1, Tick(0));
    for gate in [true, false] {
        spi.reset();
        spi.write(CR1, MASTER, !0, Tick(0));
        spi.write(DR, 1, 0xff, Tick(0));
        spi.write(DR, 2, 0xff, Tick(0));
        if gate {
            spi.set_clock_enabled(false, Tick(4))
        } else {
            spi.write(CR1, MASTER & !CR1_SPE, !0, Tick(4))
        }
        spi.sync(Tick(20), &mut port);
        assert_eq!(spi.next_event(), None);
        assert_eq!(spi.read(DR, Tick(20)), 1);
        if gate {
            spi.set_clock_enabled(true, Tick(21))
        } else {
            spi.write(CR1, MASTER, !0, Tick(21))
        }
        assert_eq!(spi.next_event(), Some(Tick(37)));
        spi.sync(Tick(37), &mut port);
        assert_eq!(spi.read(DR, Tick(37)), 2);
    }
}

pub fn mode_fault_clears_on_sr_then_cr1<I: Generation>(mut spi: Controller<I>) {
    spi.reset();
    spi.write(CR2, CR2_ERRIE, !0, Tick(0));
    spi.write(CR1, MASTER & !CR1_SSI, !0, Tick(0));
    assert!(spi.irq_line());
    assert_eq!(spi.read(CR1, Tick(0)) & (CR1_MSTR | CR1_SPE), 0);
    assert_eq!(spi.poll_status(), None);
    assert_eq!(spi.read(SR, Tick(0)) & SR_MODF, SR_MODF);
    spi.write(CR1, MASTER, !0, Tick(0));
    assert!(!spi.irq_line());
}

pub fn overrun_preserves_oldest_until_dr_then_sr<I: Generation>(mut spi: Controller<I>) {
    let mut port = loopback();
    spi.write(CR2, CR2_ERRIE, !0, Tick(0));
    spi.write(CR1, MASTER, !0, Tick(0));
    for i in 0..if I::FIFO { 5 } else { 2 } {
        let now = Tick(i * 16);
        spi.write(DR, (i + 1) as u32, 0xff, now);
        spi.sync(Tick(now.0 + 16), &mut port);
    }
    let now = Tick(80);
    assert!(spi.irq_line());
    assert_eq!(spi.read(SR, now) & SR_OVR, SR_OVR);
    assert_eq!(spi.read_lanes(DR, 0xff, now), 1);
    assert!(spi.irq_line());
    assert_eq!(spi.poll_status(), None);
    assert_eq!(spi.read(SR, now) & SR_OVR, 0);
    assert!(!spi.irq_line());
}

pub fn unsupported_modes<I: Generation>(mut spi: Controller<I>) {
    let now = Tick(0);
    for cr in [
        CR1_SPE,
        MASTER | CR1_RXONLY,
        MASTER | CR1_BIDIMODE,
        MASTER | CR1_CRCEN,
    ] {
        spi.write(CR1, cr, !0, now);
        assert!(spi.unsupported().is_none());
    }
    spi.write(CR1, CR1_CRCEN, !0, now);
    assert!(spi.unsupported().is_none());
    spi.write(I2SCFGR, I2SCFGR_I2SMOD | (1 << 10) | 6, !0, now);
    assert!(spi.unsupported().is_some());
}

pub fn register_transaction<I: Generation>(mut spi: Controller<I>) {
    let mut port = SpiPort::default();
    port.attach(SpiComponent::register_file(), Some(7));
    let mut now = Tick(0);
    // stm32g0xx-hal and stm32l4xx-hal select byte RXNE before SPE.
    // stm32f4xx-hal configures the master before enabling it separately.
    if I::FIFO {
        spi.write(CR2, CR2_DS_8BIT | CR2_FRXTH, !0, now);
    } else {
        spi.write(CR1, MASTER & !CR1_SPE, !0, now);
    }
    spi.write(CR1, MASTER, !0, now);
    for (send, expected) in [
        ([3, 0x56, 0xab], [0, 0, 0]),
        ([0x83, 0, 0], [0, 0x56, 0xab]),
    ] {
        port.set_cs_level(7, false);
        for (byte, reply) in send.into_iter().zip(expected) {
            assert_eq!(
                spi.read(SR, now) & (SR_OVR | SR_MODF | SR_TXE | SR_RXNE),
                SR_TXE
            );
            spi.write(DR, byte, 0xff, now);
            assert_eq!(spi.read(SR, now) & SR_RXNE, 0);
            now = spi.next_event().unwrap();
            spi.sync(now, &mut port);
            assert_eq!(spi.read(SR, now) & (SR_OVR | SR_MODF | SR_RXNE), SR_RXNE);
            assert_eq!(spi.read_lanes(DR, 0xff, now), reply);
        }
        assert_eq!(spi.read(SR, now) & SR_BSY, 0);
        port.set_cs_level(7, true);
        port = serde_json::from_str(&serde_json::to_string(&port).unwrap()).unwrap();
    }
}
