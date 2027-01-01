mod spi_common;
use mimop::components::spi_target::{SpiComponent, SpiPort};
use mimop::time::Tick;
use mimop_stm32_common::ip::spi_v2::{SpiV2, SpiV2Capabilities as Caps, bit::*, reg::*};
use spi_common::MASTER;
#[test]
fn frame_timing_and_irq_after_restore() {
    spi_common::frame_timing_and_irq_after_restore(SpiV2::new(Caps::I2S))
}

#[test]
fn gate_or_spe_clear_finishes_only_active_frame() {
    spi_common::gate_or_spe_clear_finishes_only_active_frame(SpiV2::new(Caps::I2S))
}

#[test]
fn mode_fault_clears_on_sr_then_cr1() {
    spi_common::mode_fault_clears_on_sr_then_cr1(SpiV2::new(Caps::I2S))
}

#[test]
fn overrun_preserves_oldest_until_dr_then_sr() {
    spi_common::overrun_preserves_oldest_until_dr_then_sr(SpiV2::new(Caps::I2S))
}

#[test]
fn unsupported_modes() {
    spi_common::unsupported_modes(SpiV2::new(Caps::I2S))
}

#[test]
fn fifo_levels_and_threshold() {
    let mut spi = SpiV2::new(Caps::BASIC);
    let mut port = SpiPort::default();
    spi.write(I2SCFGR, !0, !0, Tick(0));
    assert_eq!(spi.read(I2SCFGR, Tick(0)), 0);
    spi.write(CR2, CR2_DS_8BIT, !0, Tick(0));
    spi.write(DR, 1, 0xffff, Tick(0));
    assert_eq!(spi.read(SR, Tick(0)), (2 << SR_FTLVL_SHIFT) | SR_TXE);
    spi.write(DR, 2, 0xffff, Tick(0));
    assert_eq!(spi.read(SR, Tick(0)), (3 << SR_FTLVL_SHIFT));
    spi.write(CR1, MASTER, !0, Tick(0));
    spi.sync(Tick(16), &mut port);
    assert_eq!(
        spi.read(SR, Tick(16)),
        (2 << SR_FTLVL_SHIFT) | (1 << SR_FRLVL_SHIFT) | SR_BSY | SR_TXE
    );
    spi.sync(Tick(32), &mut port);
    assert_eq!(
        spi.read(SR, Tick(32)),
        (1 << SR_FTLVL_SHIFT) | (2 << SR_FRLVL_SHIFT) | SR_BSY | SR_TXE | SR_RXNE
    );
    spi.sync(Tick(64), &mut port);
    assert_eq!(
        spi.read(SR, Tick(64)),
        (3 << SR_FRLVL_SHIFT) | SR_TXE | SR_RXNE
    );
}

proptest::proptest! {
    #[test]
    fn packing(bits in 4u32..=16, words in proptest::array::uniform2(proptest::num::u16::ANY),
               byte in proptest::bool::ANY) {
        check_packing(bits, words, byte);
    }
}

fn check_packing(bits: u32, words: [u16; 2], byte: bool) {
    let mut spi = SpiV2::new(Caps::BASIC);
    let mut port = SpiPort::default();
    port.attach(SpiComponent::Loopback, None);
    spi.write(CR2, (bits - 1) << CR2_DS_SHIFT, !0, Tick(0));
    spi.write(CR1, MASTER, !0, Tick(0));
    for word in words {
        spi.write(DR, word as u32, 0xffff, Tick(0));
    }
    let end = Tick((if bits <= 8 { 8 } else { 4 }) * bits as u64);
    spi.sync(end, &mut port);
    let mask = (1 << bits) - 1;
    for word in words {
        let expected = word as u32 & if bits <= 8 { mask | (mask << 8) } else { mask };
        if byte {
            for byte_value in [expected & 0xff, expected >> 8] {
                assert_eq!(spi.read_lanes(DR, 0xff, end), byte_value);
            }
        } else {
            assert_eq!(spi.read(DR, end), expected);
        }
    }
    assert_eq!(spi.read(SR, end), SR_TXE);
}

#[test]
fn hal_register_transaction() {
    spi_common::register_transaction(SpiV2::new(Caps::BASIC));
}

#[test]
fn byte_lanes_and_dma() {
    let mut spi = SpiV2::new(Caps::BASIC);
    let mut port = SpiPort::default();
    port.attach(SpiComponent::Loopback, None);
    spi.write(CR2, CR2_DS_8BIT | CR2_TXDMAEN | CR2_RXDMAEN, !0, Tick(0));
    spi.write(DR, 0x4500, 0xff00, Tick(0));
    spi.write(DR, 0x1234, 0xffff, Tick(0));
    assert!(!spi.tx_dma_request());
    spi.write(CR1, MASTER, !0, Tick(0));
    assert!(spi.tx_dma_request());
    spi.sync(Tick(16), &mut port);
    assert!(!spi.rx_dma_request());
    spi.sync(Tick(48), &mut port);
    assert!(spi.rx_dma_request());
    assert_eq!(spi.read_lanes(DR, 0xff00, Tick(48)), 0x4500);
    assert_eq!(spi.read(DR, Tick(48)), 0x1234);
    assert!(!spi.rx_dma_request());
}

#[test]
fn reset_and_reserved_ds_select_eight_bits() {
    let mut spi = SpiV2::new(Caps::BASIC);
    let now = Tick(0);
    assert_eq!(spi.read(CR2, now), 0x0700);
    for ds in 0..=2 {
        spi.write(CR2, (ds << CR2_DS_SHIFT) | CR2_TXDMAEN, !0, now);
        assert_eq!(spi.read(CR2, now), CR2_DS_8BIT | CR2_TXDMAEN);
    }
    spi.write(CR2, 3 << CR2_DS_SHIFT, !0, now);
    spi.reset();
    assert_eq!(spi.read(CR2, now), CR2_DS_8BIT);
}

#[test]
fn four_bit_frames_pack_low_first_and_ignore_dma_parity_hints() {
    let mut spi = SpiV2::new(Caps::BASIC);
    let mut port = spi_common::loopback();
    let config = (3 << CR2_DS_SHIFT) | CR2_LDMATX | CR2_LDMARX | CR2_RXDMAEN | CR2_TXDMAEN;
    spi.write(CR2, config, !0, Tick(0));
    assert_eq!(spi.read(CR2, Tick(0)), config);
    spi.write(CR1, MASTER, !0, Tick(0));
    spi.write(DR, 0xfabc, 0xffff, Tick(0));
    assert_eq!(spi.next_event(), Some(Tick(8)));
    spi.sync(Tick(8), &mut port);
    assert!(!spi.rx_dma_request());
    assert_eq!(spi.next_event(), Some(Tick(16)));
    spi.sync(Tick(16), &mut port);
    assert!(spi.rx_dma_request());
    assert_eq!(spi.read_lanes(DR, 0xffff, Tick(16)), 0x0a0c);
    assert_eq!(spi.read(SR, Tick(16)), SR_TXE);
}

#[test]
fn restored_cr2_must_have_a_valid_frame_size() {
    use mimop::state::RestoreState;
    let mut state = serde_json::to_value(SpiV2::new(Caps::BASIC)).unwrap();
    state["cr2"] = CR2_FRXTH.into();
    let spi: SpiV2 = serde_json::from_value(state).unwrap();
    assert!(spi.validate_restored().is_err());
}

#[test]
fn ti_mode_enabled() {
    let mut spi = SpiV2::new(Caps::BASIC);
    spi.write(CR2, CR2_FRF, CR2_FRF, Tick(0));
    assert_eq!(spi.unsupported(), None);
    spi.write(CR1, MASTER, !0, Tick(0));
    assert_eq!(spi.unsupported(), None);
}

// RM0444 §35.5.14. The TX DMA count excludes both CRC bytes.
#[test]
fn dma_crc16_after_last_byte() {
    let mut s = SpiV2::new(Caps::BASIC);
    let t = Tick(0);
    s.write(CR2, CR2_DS_8BIT | CR2_FRXTH | CR2_TXDMAEN, !0, t);
    s.write(CRCPR, 0x1021, !0, t);
    s.write(CR1, spi_common::MASTER | CR1_CRCEN | CR1_CRCL, !0, t);
    s.write(DR, 1, 255, t);
    s.dma_complete(true);
    let mut port = spi_common::loopback();
    for (tick, expected) in [(16, 1), (32, 0x10), (48, 0x21)] {
        s.sync(Tick(tick), &mut port);
        assert_eq!(s.read_lanes(DR, 255, Tick(tick)), expected);
    }
    assert_eq!(s.next_event(), None);
    assert_eq!(s.read(SR, Tick(48)) & SR_CRCERR, 0);
}

// RM0444 §35.5.14. The first data after a CRC phase starts a fresh calculation.
#[test]
fn successive_crc_blocks_and_error_clear() {
    let mut s = SpiV2::new(Caps::BASIC);
    let t = Tick(0);
    s.write(CR1, CR1_SPE | CR1_CRCEN, !0, t);
    for _ in 0..2 {
        s.write(CR1, CR1_CRCNEXT, CR1_CRCNEXT, t);
        s.slave_frame(1, 8);
        assert_eq!(s.read(RXCRCR, t), 7);
        s.slave_frame(0, 8);
        assert_ne!(s.read(SR, t) & SR_CRCERR, 0);
        s.write(SR, 0, !0, t);
        assert_eq!(s.read(SR, t) & SR_CRCERR, 0);
        s.read(DR, t);
    }
}

// RM0444 §35.5, disable procedure. Finish the current RX frame and retain it.
#[test]
fn half_duplex_turnaround_and_stop() {
    let mut s = SpiV2::new(Caps::BASIC);
    let mut p = spi_common::loopback();
    s.write(
        CR2,
        CR2_DS_8BIT | CR2_FRXTH | CR2_RXDMAEN | CR2_RXNEIE,
        !0,
        Tick(0),
    );
    s.write(CR1, MASTER | CR1_BIDIMODE | CR1_BIDIOE, !0, Tick(0));
    s.write(DR, 0x43, 255, Tick(0));
    s.sync(Tick(16), &mut p);
    assert_eq!(s.next_event(), None);
    assert!(!s.irq_line() && !s.rx_dma_request());
    s.write(CR1, 0, CR1_BIDIOE, Tick(16));
    assert_eq!(s.next_event(), Some(Tick(32)));
    s.write(CR1, 0, CR1_SPE, Tick(22));
    s.sync(Tick(40), &mut p);
    assert!(s.irq_line() && s.rx_dma_request());
    assert_eq!(s.next_event(), None);
    s.read_lanes(DR, 255, Tick(40));
    assert!(!s.irq_line());
}

// RM0444 §35.5.14 and RM0351 §42.4.14 compare only after the last CRC byte.
#[test]
fn crc16_defers_first_byte_error_and_irq() {
    let mut s = SpiV2::new(Caps::BASIC);
    let t = Tick(0);
    s.write(CR2, CR2_DS_8BIT | CR2_ERRIE, !0, t);
    s.write(CRCPR, 0x1021, !0, t);
    s.write(CR1, CR1_SPE | CR1_CRCEN | CR1_CRCL | CR1_CRCNEXT, !0, t);
    s.slave_frame(1, 8);
    s.slave_frame(0x11, 8);
    assert_eq!(s.read(SR, t) & SR_CRCERR, 0);
    assert!(!s.irq_line());
    let mut restored: SpiV2 = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
    restored.slave_frame(0x21, 8);
    assert_ne!(restored.read(SR, t) & SR_CRCERR, 0);
    assert!(restored.irq_line());
}

// RM0444 §35.5.13. The extra bit carries the next pulse after a short word.
#[test]
fn ti_short_word_dummy_clock() {
    for bits in [4, 5, 6] {
        let (mut m, mut s) = (SpiV2::new(Caps::I2S), SpiV2::new(Caps::I2S));
        for (ip, role) in [(&mut m, MASTER), (&mut s, CR1_SPE)] {
            ip.write(CR2, CR2_FRF | CR2_FRXTH | ((bits - 1) << 8), !0, Tick(0));
            ip.write(CR1, role, !0, Tick(0));
        }
        m.write(DR, 0x0709, 0xffff, Tick(0));
        m.observe_frame();
        let end = 2 + 4 * (u64::from(bits) + u64::from(bits < 6));
        m.sync_wired(Tick(end - 1), &mut s);
        assert_eq!(m.next_event(), Some(Tick(end)));
        m.sync_wired(Tick(end), &mut s);
        assert_eq!(m.next_event(), None);
        assert_eq!(s.read(SR, Tick(end)) & SR_FRE, 0);
        assert_eq!(s.read(DR, Tick(end)), 0x0709);
    }
}

// RM0444 §§35.5.12–13 and RM0351 §§42.4.12–13. The frame bus keeps
// one deadline per word, with the same idle periods as the pad transport.
#[test]
fn pulse_and_ti_batch_timing() {
    for (format, bits, first, end) in [
        (CR2_FRF, 4, 12, 22),
        (CR2_FRF, 5, 14, 26),
        (CR2_FRF, 8, 18, 34),
        (CR2_NSSP | CR2_SSOE, 8, 16, 36),
    ] {
        let mut s = SpiV2::new(Caps::I2S);
        s.write(CR2, format | CR2_FRXTH | ((bits - 1) << 8), !0, Tick(0));
        s.write(CR1, CR1_MSTR | CR1_SPE, !0, Tick(0));
        s.write(DR, 0x0709, 0xffff, Tick(0));
        let mut p = spi_common::loopback();
        assert_eq!(s.next_event(), Some(Tick(first)));
        s.sync(Tick(first), &mut p);
        assert_eq!(s.next_event(), Some(Tick(end)));
        s.sync(Tick(end), &mut p);
        assert_eq!(s.read(DR, Tick(end)), 0x0709);
    }
}

// RM0444 Fig. 369 and RM0351 Fig. 471. SCK remains idle during NSSP.
#[test]
fn motorola_pulse_pads() {
    for mode in [0, CR1_CPOL, CR1_CPHA, CR1_CPOL | CR1_CPHA] {
        let mut m = SpiV2::new(Caps::I2S);
        let mut s = SpiV2::new(Caps::I2S);
        m.write(
            CR2,
            CR2_NSSP | CR2_SSOE | CR2_DS_8BIT | CR2_FRXTH,
            !0,
            Tick(0),
        );
        m.write(CR1, CR1_MSTR | CR1_SPE | mode, !0, Tick(0));
        m.bind_master([Some(0), Some(1), Some(2), Some(3)], true, |_| None);
        s.write(CR1, CR1_SPE | mode, !0, Tick(0));
        m.write(DR, 0xc381, 65535, Tick(0));
        let pulse = mode & CR1_CPHA == 0;
        let end = if pulse { 36 } else { 32 };
        for t in 1..=end {
            m.sync_wired(Tick(t), &mut s);
            let mut levels = [None; 4];
            m.publish_master(|k, v| levels[k as usize] = v);
            assert_eq!(levels[0], Some(pulse && (17..19).contains(&t)), "tick {t}");
            if pulse && (17..=20).contains(&t) {
                assert_eq!(levels[1], Some(mode & CR1_CPOL != 0));
            }
        }
        assert_eq!(s.read(DR, Tick(end)), 0xc381);
    }
}

// RM0444 §35.5.12 Fig. 369 and RM0351 §42.4.12 Fig. 471.
// A refill cannot shorten the high period, even after restoring the final trailing edge.
#[test]
fn nssp_empty_and_late_refill() {
    use mimop::state::RestoreState;
    for half in [1, 4] {
        for delay in [0, 1, 2, 3, 12] {
            let mut m = SpiV2::new(Caps::I2S);
            let mut s = SpiV2::new(Caps::I2S);
            let cfg = CR2_DS_8BIT | CR2_FRXTH;
            m.set_apb_divider(half as u32, Tick(0));
            m.write(CR2, cfg | CR2_NSSP | CR2_SSOE, !0, Tick(0));
            m.write(CR1, CR1_MSTR | CR1_SPE, !0, Tick(0));
            m.bind_master([Some(0), Some(1), Some(2), Some(3)], true, |_| None);
            s.write(CR2, cfg, !0, Tick(0));
            s.write(CR1, CR1_SPE, !0, Tick(0));
            m.write(DR, 0x93, 255, Tick(0));
            let end = Tick(16 * half);
            m.sync_wired(end, &mut s);
            assert_eq!(m.read(SR, end) & SR_BSY, 0);
            assert_eq!(m.next_event(), Some(Tick(17 * half)));
            m = serde_json::from_slice(&serde_json::to_vec(&m).unwrap()).unwrap();
            m.validate_restored().unwrap();
            m.bind_master([Some(0), Some(1), Some(2), Some(3)], true, |_| None);
            let restart = 16 + delay;
            let low = restart.max(19);
            for t in 16..=low + 18 {
                let now = Tick(t * half);
                m.sync_wired(now, &mut s);
                if t == restart {
                    m.write(DR, 0x26, 255, now);
                }
                let mut pins = [None; 4];
                m.publish_master(|k, v| pins[k as usize] = v);
                assert_eq!(
                    pins[0],
                    Some((17..low).contains(&t) || t >= low + 18),
                    "delay {delay} tick {t}"
                );
                if t <= low + 1 {
                    assert_eq!(pins[1], Some(false));
                }
            }
            assert_eq!(m.next_event(), None);
            assert_eq!(s.read(DR, Tick((low + 18) * half)), 0x2693);
        }
    }
}

// RM0444 §§35.5.9, 35.5.14 and RM0351 §§42.4.9, 42.4.14.
// The receive-only CRC buffer holds one frame regardless of FRXTH.
#[test]
fn crc_receiver_single_buffer() {
    for mode in [CR1_RXONLY, CR1_BIDIMODE] {
        for bits in [8, 16] {
            let mut s = SpiV2::new(Caps::BASIC);
            let t = Tick(0);
            s.write(
                CR2,
                (bits - 1) << CR2_DS_SHIFT | CR2_RXDMAEN | CR2_RXNEIE | CR2_ERRIE,
                !0,
                t,
            );
            s.write(CR1, CR1_SPE | mode | CR1_CRCEN, !0, t);
            assert_eq!(s.slave_frame(0x35, bits as u8), None);
            assert!(s.rx_dma_request() && s.irq_line());
            assert_eq!(
                s.read(SR, t) & (SR_OVR | SR_RXNE | 3 << SR_FRLVL_SHIFT),
                SR_RXNE
            );
            let mut restored: SpiV2 =
                serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
            restored.slave_frame(0x9a, bits as u8);
            assert_ne!(restored.read(SR, t) & SR_OVR, 0);
            assert_eq!(restored.read(DR, t), 0x35);
            assert!(!restored.rx_dma_request() && restored.irq_line());
            restored.read(SR, t);
            assert!(!restored.irq_line());
        }
    }
}

// RM0444 §35.5.14. The RX DMA count excludes both halves of CRC16.
#[test]
fn receiver_dma_crc16_single_buffer() {
    let mut s = SpiV2::new(Caps::I2S);
    let mut port = SpiPort::default();
    port.idle_miso = 1;
    let t = Tick(0);
    s.write(CR2, CR2_DS_8BIT | CR2_RXDMAEN | CR2_ERRIE, !0, t);
    s.write(CRCPR, 0x1021, !0, t);
    s.write(CR1, MASTER | CR1_RXONLY | CR1_CRCL | CR1_CRCEN, !0, t);
    s.sync(Tick(15), &mut port);
    assert!(!s.rx_dma_request());
    s.sync(Tick(16), &mut port);
    assert!(s.rx_dma_request());
    assert_eq!(s.read(DR, Tick(16)), 1);
    s.dma_complete(false);
    for (tick, byte) in [(32, 0x10), (48, 0x21)] {
        port.idle_miso = byte;
        s.sync(Tick(tick), &mut port);
        assert_eq!(s.read(DR, Tick(tick)), u32::from(byte));
        assert!(!s.irq_line());
    }
    assert_eq!(s.read(RXCRCR, Tick(48)), 0x1021);
}
