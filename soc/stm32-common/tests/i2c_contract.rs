#[path = "i2c_support/trace.rs"]
mod trace;
use mimop::components::i2c_target::*;
use mimop::{state::RestoreState, time::Tick};
use mimop_stm32_common::ip::i2c::{I2c, bit::*, reg::*};
use trace::Trace;
const TARGET: u32 = 0x50 << 1;
struct Bus {
    controller: I2c,
    peer: Trace,
    ticks: u64,
}
impl Bus {
    fn new() -> Self {
        let mut peer = I2cPort::default();
        let mut device = I2cComponent::eeprom24(80, 256, 8, 1);
        device.start();
        for byte in [0, 10, 11, 12, 13, 14] {
            device.write(byte);
        }
        device.stop();
        peer.attach(device);
        let mut bus = Self {
            controller: I2c::new(true),
            peer: Trace {
                port: peer,
                ..Default::default()
            },
            ticks: 0,
        };
        bus.write(CCR, 1);
        bus.write(CR2, CR2_ITERREN | CR2_ITEVTEN | CR2_ITBUFEN);
        bus
    }
    fn write(&mut self, offset: u32, value: u32) {
        self.controller.write(offset, value, !0, Tick(self.ticks))
    }
    fn read(&mut self, offset: u32) -> u32 {
        self.controller.read(offset, Tick(self.ticks))
    }
    fn advance(&mut self, count: u64) {
        self.ticks += count;
        self.controller.sync(Tick(self.ticks), &mut self.peer)
    }
    fn address(&mut self, address: u32) {
        assert_eq!(self.read(CR1) & CR1_STOP, 0);
        self.write(SR1, 0);
        self.write(
            CR1,
            CR1_PE | CR1_START | if address & 1 != 0 { CR1_ACK } else { 0 },
        );
        self.advance(1);
        assert_eq!(self.read(SR1) & SR1_SB, 0);
        self.advance(1);
        assert!(self.controller.ev_irq_line());
        assert_eq!(self.read(SR1), SR1_SB);
        assert_eq!(self.read(SR2) & (SR2_MSL | SR2_BUSY), SR2_MSL | SR2_BUSY);
        self.write(DR, address);
        self.advance(17);
        assert_eq!(self.read(SR1) & SR1_ADDR, 0);
        self.advance(1);
    }
    fn random_read(&mut self) {
        self.address(TARGET);
        assert_eq!(self.read(SR1) & SR1_ADDR, SR1_ADDR);
        assert_eq!(self.read(SR2), SR2_MSL | SR2_BUSY | SR2_TRA);
        assert_eq!(self.read(SR1), SR1_TXE);
        self.write(DR, 0);
        self.advance(18);
        assert_eq!(self.read(SR1), SR1_BTF | SR1_TXE);
        self.address(TARGET | 1);
        assert_eq!(self.read(SR2), SR2_MSL | SR2_BUSY);
        assert_eq!(self.read(SR1), SR1_ADDR);
    }
    fn stopped(&mut self) {
        if let Some((last, rest)) = self.peer.acks.split_last() {
            assert!(!last);
            assert!(rest.iter().all(|ack| *ack));
        }
        self.advance(2);
        assert_eq!(self.read(CR1) & CR1_STOP, 0);
        assert_eq!(self.read(SR2), 0);
        assert_eq!(self.read(SR1), 0);
        assert_eq!(self.controller.next_event(), None);
    }
}

#[test]
fn rm0383_single() {
    let mut bus = Bus::new();
    bus.random_read();
    bus.write(CR1, CR1_PE);
    bus.read(SR2);
    bus.write(CR1, CR1_PE | CR1_STOP);
    bus.advance(18);
    assert_eq!(bus.read(SR1), SR1_RXNE);
    assert_eq!(bus.read(DR), 10);
    bus.stopped();
}

#[test]
fn f1_pos_two() {
    let mut bus = Bus::new();
    bus.random_read();
    bus.write(CR1, CR1_PE | CR1_ACK | CR1_POS);
    bus.read(SR2);
    bus.write(CR1, CR1_PE | CR1_POS);
    bus.advance(36);
    assert_eq!(bus.read(SR1), SR1_BTF | SR1_RXNE);
    assert_eq!(bus.controller.next_event(), None);
    bus.write(CR1, CR1_PE | CR1_POS | CR1_STOP);
    assert_eq!(bus.read(DR), 10);
    assert_eq!(bus.read(DR), 11);
    bus.stopped();
}

#[test]
fn last_three_btf() {
    for f1 in [true, false] {
        let mut bus = Bus::new();
        bus.random_read();
        bus.read(SR2);
        bus.advance(18);
        assert_eq!(bus.read(SR1), SR1_RXNE);
        assert_eq!(bus.read(DR), 10);
        bus.advance(36);
        assert_eq!(bus.read(SR1), SR1_BTF | SR1_RXNE);
        bus.write(CR1, CR1_PE);
        assert_eq!(bus.read(DR), 11);
        if !f1 {
            bus.advance(18);
            assert_eq!(bus.read(SR1), SR1_BTF | SR1_RXNE);
        }
        bus.write(CR1, CR1_PE | CR1_STOP);
        assert_eq!(bus.read(DR), 12);
        if f1 {
            bus.advance(18);
        }
        assert_eq!(bus.read(SR1), SR1_RXNE);
        assert_eq!(bus.read(DR), 13);
        bus.stopped();
    }
}

#[test]
fn f4_poll_rxne() {
    for count in 1..=4 {
        let mut bus = Bus::new();
        bus.random_read();
        bus.read(SR2);
        for i in 0..count {
            if i + 1 == count {
                bus.write(CR1, CR1_PE | CR1_STOP);
            }
            bus.advance(18);
            assert_eq!(bus.read(SR1), SR1_RXNE);
            assert_eq!(bus.read(DR), 10 + i);
        }
        bus.stopped();
    }
}

#[test]
fn dma_last() {
    let mut bus = Bus::new();
    bus.random_read();
    bus.write(CR2, CR2_DMAEN | CR2_LAST);
    bus.controller.set_dma_remaining(3);
    bus.read(SR2);
    for i in 0..3 {
        bus.advance(18);
        assert!(bus.controller.rx_dma_request());
        assert_eq!(bus.read(DR), 10 + i);
        bus.controller.set_dma_remaining(2 - i);
        assert!(!bus.controller.rx_dma_request());
    }
    assert_eq!(bus.controller.next_event(), None);
    bus.write(CR1, CR1_PE | CR1_STOP);
    bus.stopped();
}

#[test]
fn f1_pipeline_restore() {
    let mut bus = Bus::new();
    bus.address(TARGET);
    bus.read(SR1);
    bus.read(SR2);
    bus.write(CR2, CR2_DMAEN);
    bus.write(DR, 0);
    assert!(bus.controller.tx_dma_request());
    bus.write(DR, 99);
    assert!(!bus.controller.tx_dma_request());
    bus.advance(19);
    let state = serde_json::to_string(&(&bus.controller, &bus.peer.port)).unwrap();
    let (mut controller, mut peer): (I2c, I2cPort) = serde_json::from_str(&state).unwrap();
    controller.validate_restored().unwrap();
    controller.rebuild_caches();
    bus.advance(17);
    controller.sync(Tick(bus.ticks), &mut peer);
    assert_eq!(
        serde_json::to_string(&(controller, peer)).unwrap(),
        serde_json::to_string(&(&bus.controller, &bus.peer.port)).unwrap()
    );
    assert_eq!(bus.read(SR1), SR1_BTF | SR1_TXE);
}

#[test]
fn nack_and_extended_modes() {
    let mut bus = Bus::new();
    bus.address(42);
    assert!(bus.controller.er_irq_line());
    assert_eq!(bus.read(SR1), SR1_AF);
    bus.write(SR1, 0);
    assert!(!bus.controller.irq_line());
    bus.write(CR1, CR1_PE | CR1_STOP);
    bus.stopped();
    bus.address(u32::from(DR_TEN_BIT_PREFIX));
    assert_eq!(bus.read(SR1) & (SR1_ADD10 | SR1_STOPF), 0);
    assert!(bus.controller.unsupported().is_none());
    for bit in [CR1_SMBUS, CR1_ENPEC, CR1_ENGC, CR1_PEC] {
        bus.write(CR1, CR1_SWRST);
        assert_eq!(bus.read(CCR), 0);
        assert!(bus.controller.unsupported().is_none());
        bus.write(CR1, bit | CR1_PE);
        assert!(bus.controller.unsupported().is_none());
    }
}

#[test]
fn timing_gate_and_reset() {
    for (ccr, ticks) in [(2, 8), (CCR_FS | 2, 12), (CCR_FS | CCR_DUTY | 2, 100)] {
        let mut bus = Bus::new();
        bus.controller.set_apb_divider(2, Tick(0));
        bus.write(CCR, 0);
        bus.write(CR1, CR1_PE | CR1_START);
        assert_eq!(bus.controller.next_event(), None);
        bus.write(CCR, ccr);
        assert_eq!(bus.controller.next_event(), Some(Tick(ticks)));
        bus.controller.set_clock_enabled(false, Tick(0));
        bus.advance(ticks);
        bus.controller.set_clock_enabled(true, Tick(ticks));
        assert_eq!(bus.read(SR1), SR1_SB);
        bus.write(DR, TARGET);
        bus.write(CR1, 0);
        bus.advance(ticks * 9);
        assert_eq!(bus.read(SR2), 0);
        bus.controller.write(FLTR, 0xff, 0xff, Tick(bus.ticks));
        assert_eq!(bus.read(FLTR), FLTR_WRITABLE);
        bus.controller.reset();
        assert_eq!(bus.read(TRISE), 2);
        assert_eq!(I2c::new(false).writable_mask(FLTR), 0);
    }
}

#[test]
fn data_nack_and_buffer_irq_mask() {
    let mut bus = Bus::new();
    bus.address(TARGET);
    bus.read(SR1);
    bus.read(SR2);
    assert!(bus.controller.ev_irq_line());
    bus.write(CR2, CR2_ITERREN | CR2_ITEVTEN);
    assert!(!bus.controller.ev_irq_line());
    bus.peer.reject_data = true;
    bus.write(DR, 0);
    bus.advance(18);
    assert!(bus.controller.er_irq_line());
    assert_eq!(bus.read(SR1), SR1_AF);
    bus.controller.write(SR1, 0, 0xff, Tick(bus.ticks));
    assert!(bus.controller.er_irq_line());
}

#[test]
fn invalid_restore() {
    let mut s = serde_json::to_value(I2c::new(false)).unwrap();
    s["div"] = 0.into();
    assert!(
        serde_json::from_value::<I2c>(s)
            .unwrap()
            .validate_restored()
            .is_err()
    );
}

#[test]
fn missing_sr1_read_cannot_advance_address() {
    let mut bus = Bus::new();
    bus.write(CR1, CR1_PE | CR1_START);
    bus.advance(2);
    bus.write(DR, TARGET);
    assert_eq!(bus.controller.next_event(), None);
    assert_eq!(bus.read(SR1), SR1_SB);
    bus.write(DR, TARGET);
    bus.advance(18);
    bus.read(SR2);
    assert_eq!(bus.read(SR1), SR1_ADDR);
}

#[test]
fn dma_last_single_and_pos_before_addr_clear() {
    for pos in [false, true] {
        let mut bus = Bus::new();
        bus.random_read();
        if pos {
            bus.write(CR1, CR1_PE | CR1_POS);
        } else {
            bus.write(CR2, CR2_DMAEN | CR2_LAST);
            bus.controller.set_dma_remaining(1);
        }
        bus.read(SR2);
        bus.advance(90);
        assert_eq!(bus.controller.next_event(), None);
        if pos {
            assert_eq!(bus.peer.acks, [true, false]);
        } else {
            assert_eq!(bus.peer.acks, [false]);
        }
    }
}

#[test]
fn port_rejects_malformed_saved_geometry() {
    let mut bus = Bus::new();
    bus.random_read();
    bus.peer.port.validate_restored().unwrap();
    let mut s = serde_json::to_value(&bus.peer.port).unwrap();
    s["components"][0]["Eeprom24"]["page_size"] = 0.into();
    assert!(
        serde_json::from_value::<I2cPort>(s)
            .unwrap()
            .validate_restored()
            .is_err()
    );
}

#[test]
fn repeated_start_preserves_unread_final_byte() {
    let mut bus = Bus::new();
    bus.random_read();
    bus.write(CR1, CR1_PE);
    bus.read(SR2);
    bus.write(CR1, CR1_PE | CR1_START);
    bus.advance(20);
    assert_eq!(bus.read(SR1), SR1_SB | SR1_RXNE);
    assert_eq!(bus.read(DR), 10);
    assert_eq!(bus.read(SR1), SR1_SB);
}

#[test]
fn master_phases_follow_ccr_and_require_a_fresh_addr_observation() {
    for (ccr, bit_ticks) in [(2, 8), (CCR_FS | 2, 12), (CCR_FS | CCR_DUTY | 2, 100)] {
        let mut bus = Bus::new();
        bus.controller.set_apb_divider(2, Tick(0));
        bus.write(CCR, ccr);
        bus.write(CR1, CR1_PE | CR1_START);
        for (bits, status) in [
            (1, SR1_SB),
            (10, SR1_ADDR),
            (19, SR1_TXE | SR1_BTF),
            (20, 0),
        ] {
            let end = bits * bit_ticks;
            assert_eq!(bus.controller.next_event(), Some(Tick(end)));
            bus.advance(end - bus.ticks);
            if status == SR1_ADDR {
                assert_eq!(bus.read(SR2), SR2_BUSY | SR2_MSL | SR2_TRA);
            }
            assert_eq!(bus.read(SR1), status);
            match status {
                SR1_SB => bus.write(DR, TARGET),
                SR1_ADDR => {
                    bus.read(SR1);
                    bus.write(DR, 0);
                    bus.read(SR2);
                    assert_eq!(bus.read(SR1), SR1_TXE);
                    bus.write(DR, 0);
                }
                0 => assert_eq!(bus.read(SR2), 0),
                _ => bus.write(CR1, CR1_PE | CR1_STOP),
            }
        }
    }
}

#[test]
fn dma_refresh_accounts_for_the_already_buffered_second_byte() {
    let mut bus = Bus::new();
    bus.random_read();
    bus.write(CR2, CR2_DMAEN | CR2_LAST);
    bus.controller.set_dma_remaining(3);
    bus.read(SR2);
    bus.advance(36);
    assert_eq!(bus.read(DR), 10);
    bus.controller.set_dma_remaining(2);
    bus.advance(18);
    assert_eq!(bus.peer.acks, [true, true, false]);
    assert_eq!(bus.controller.next_event(), None);
}

#[test]
fn disabled_state_rejects_stopf_and_add10() {
    for flag in [SR1_STOPF, SR1_ADD10] {
        let mut state = serde_json::to_value(I2c::new(true)).unwrap();
        state["sr1"] = flag.into();
        let controller: I2c = serde_json::from_value(state).unwrap();
        assert!(controller.validate_restored().is_err());
    }
}

#[test]
fn dma_enabled_tracks_cr2_and_reset() {
    let mut bus = Bus::new();
    assert!(!bus.controller.dma_enabled());
    bus.write(CR2, CR2_DMAEN);
    assert!(bus.controller.dma_enabled());
    bus.controller.reset();
    assert!(!bus.controller.dma_enabled());
}

#[test]
fn software_reset_holds_until_cleared() {
    let mut bus = Bus::new();
    bus.write(CR1, CR1_SWRST | CR1_PE);
    assert_eq!(bus.read(CR1), CR1_SWRST);
    bus.controller.validate_restored().unwrap();
    bus.write(CCR, 7);
    assert_eq!(bus.read(CCR), 0);
    bus.write(CR1, 0);
    bus.write(CCR, 1);
    bus.write(CR2, CR2_ITEVTEN);
    bus.address(TARGET);
    assert_eq!(bus.read(SR1), SR1_ADDR);
}

// RM0008 §26.3.2–3, RM0383 §18.3.2–3. EV9 precedes the low address.
#[test]
fn ten_bit_write_stretches_then_stops() {
    let mut m = I2c::new(false);
    let mut s = I2c::new(false);
    s.write(OAR1, 0x82ab, !0, Tick(0));
    s.write(CR1, CR1_PE | CR1_ACK, !0, Tick(0));
    s.write(CR2, CR2_DMAEN | CR2_ITEVTEN, !0, Tick(0));
    m.write(CCR, 1, !0, Tick(0));
    m.write(CR1, CR1_PE | CR1_START, !0, Tick(0));
    m.sync(Tick(2), &mut s);
    assert_eq!(m.read(SR1, Tick(2)), SR1_SB);
    m.write(DR, 0xf4, !0, Tick(2));
    m.sync(Tick(20), &mut s);
    assert_eq!(m.read(SR1, Tick(20)), SR1_ADD10);
    m.write(DR, 0xab, !0, Tick(20));
    m.sync(Tick(38), &mut s);
    assert_eq!(m.read(SR1, Tick(38)), SR1_ADDR);
    m.read(SR2, Tick(38));
    m.write(DR, 42, !0, Tick(38));
    m.write(CR1, CR1_PE | CR1_STOP, !0, Tick(38));
    m.sync(Tick(60), &mut s);
    assert!(s.ev_irq_line());
    assert_eq!(s.read(SR1, Tick(60)), SR1_ADDR);
    assert_eq!(s.read(SR2, Tick(60)), SR2_BUSY);
    m.sync(Tick(100), &mut s);
    assert!(s.rx_dma_request());
    assert_eq!(s.read(DR, Tick(100)), 42);
    assert_eq!(s.read(SR1, Tick(100)), SR1_STOPF);
    s.write(CR1, CR1_PE, !0, Tick(100));
    assert!(!s.ev_irq_line());
}

// RM0383 §18.3.2 and I2C_SR1. Overrun drops the incoming byte.
#[test]
fn general_call_overrun_and_smbus_headers() {
    use mimop_stm32_common::ip::i2c::I2cBus;
    let mut s = I2c::new(true);
    s.write(
        CR1,
        CR1_PE | CR1_ACK | CR1_ENGC | CR1_NOSTRETCH | CR1_SMBUS | CR1_ENARP | CR1_SMBTYPE,
        !0,
        Tick(0),
    );
    for (a, flag) in [(8, SR2_SMBHOST), (0x61, SR2_SMBDEFAULT), (0, SR2_GENCALL)] {
        s.start();
        assert!(s.address(a, false));
        assert_ne!(s.read(SR1, Tick(0)) & SR1_ADDR, 0);
        assert_eq!(s.read(SR2, Tick(0)), flag | SR2_BUSY);
    }
    assert!(I2cBus::write(&mut s, 3));
    assert!(I2cBus::write(&mut s, 7));
    assert_ne!(s.read(SR1, Tick(0)) & SR1_OVR, 0);
    assert_eq!(s.read(DR, Tick(0)), 3);
}

// RM0383 §18.3.9 and RM0008 packet error checking. EOT_1 selects
// the next byte for checking and the DMA still receives it.
#[test]
fn slave_dma_checks_pec() {
    use mimop_stm32_common::ip::i2c::I2cBus;
    for pec in [0x11, 0x10] {
        let mut s = I2c::new(true);
        s.write(
            CR1,
            CR1_PE | CR1_ACK | CR1_ENPEC | CR1_SMBUS | CR1_ENARP,
            !0,
            Tick(0),
        );
        s.write(CR2, CR2_DMAEN | CR2_LAST | CR2_ITERREN, !0, Tick(0));
        s.start();
        assert!(s.address(0x61, false));
        s.read_status();
        s.read(SR2, Tick(0));
        s.set_dma_remaining(2);
        assert!(I2cBus::write(&mut s, 42));
        assert_eq!(s.read(DR, Tick(0)), 42);
        s.set_dma_remaining(1);
        assert_eq!(I2cBus::write(&mut s, pec), pec == 0x11);
        assert_eq!(s.er_irq_line(), pec != 0x11);
        assert!(s.rx_dma_request());
        assert_eq!(s.read(DR, Tick(0)), u32::from(pec));
    }
}

// RM0008 §26.3.3, ten-bit controller receiver. EV9 occurs only on the write header.
#[test]
fn ten_bit_read_repeats_only_the_header() {
    let mut m = I2c::new(false);
    let mut s = I2c::new(false);
    s.write(OAR1, 0x82ab, !0, Tick(0));
    s.write(CR1, CR1_PE | CR1_ACK, !0, Tick(0));
    s.write(CR2, CR2_DMAEN | CR2_ITERREN, !0, Tick(0));
    m.write(CCR, 1, !0, Tick(0));
    m.write(CR1, CR1_PE | CR1_START, !0, Tick(0));
    for (t, flag, data) in [(2, SR1_SB, 0xf4), (20, SR1_ADD10, 0xab)] {
        m.sync(Tick(t), &mut s);
        assert_eq!(m.read_status(), flag);
        m.write(DR, data, !0, Tick(t));
    }
    for (t, dir) in [(38, 0), (58, SR2_TRA)] {
        m.sync(Tick(t), &mut s);
        assert_eq!(m.read_status(), SR1_ADDR);
        assert_eq!(s.read_status(), SR1_ADDR);
        m.read(SR2, Tick(t));
        assert_eq!(s.read(SR2, Tick(t)), SR2_BUSY | dir);
        if dir == 0 {
            m.write(CR1, CR1_PE | CR1_START, !0, Tick(t));
            m.sync(Tick(40), &mut s);
            assert_eq!(m.read_status(), SR1_SB);
            m.write(DR, 0xf5, !0, Tick(40));
        }
    }
    assert!(s.tx_dma_request());
    s.write(DR, 0x65, !0, Tick(58));
    m.write(CR1, CR1_PE | CR1_STOP, !0, Tick(58));
    m.sync(Tick(78), &mut s);
    assert!(s.er_irq_line());
    assert_eq!(s.read_status(), SR1_AF);
    assert_eq!(m.read(DR, Tick(78)), 0x65);
}
