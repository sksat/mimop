use mimop_core::time::Tick;
use mimop_peripheral_ip::ethernet::{EthernetPort, Lan8742a};
use mimop_stm32_common::ip::eth::{Eth, Memory, reg::*};

const HZ: u64 = 200_000_000;
const START: u64 = HZ / 10;
const FRAME: u64 = 1344;
const TX: u32 = 0x100;
const RX: u32 = 0x200;
const MAC: u32 = 0x6003;

#[derive(Clone)]
struct Ram(Vec<u8>);
impl Memory for Ram {
    fn read(&mut self, a: u32, b: &mut [u8]) -> Result<(), ()> {
        b.copy_from_slice(
            self.0
                .get(a as usize..)
                .and_then(|x| x.get(..b.len()))
                .ok_or(())?,
        );
        Ok(())
    }

    fn write(&mut self, a: u32, b: &[u8]) -> Result<(), ()> {
        self.0
            .get_mut(a as usize..)
            .and_then(|x| x.get_mut(..b.len()))
            .ok_or(())?
            .copy_from_slice(b);
        Ok(())
    }
}

#[derive(Clone)]
struct Rig {
    eth: Eth,
    ram: Ram,
    phy: Lan8742a,
    port: EthernetPort,
    t: Tick,
}

impl Rig {
    fn new() -> Self {
        let mut phy = Lan8742a::new(0, HZ);
        phy.set_plugged(true, Tick(0));
        assert!(phy.link_up(Tick(START)));
        let mut port = EthernetPort::default();
        port.set_plugged(true);
        Self {
            eth: Eth::new(HZ, 1, true),
            ram: Ram(vec![0; 8192]),
            phy,
            port,
            t: Tick(START),
        }
    }

    fn write(&mut self, r: u32, v: u32) -> Result<(), &'static str> {
        self.eth.write(
            r,
            v,
            !0,
            self.t,
            &mut self.ram,
            &mut self.port,
            &mut self.phy,
        )
    }

    fn w(&mut self, r: u32, v: u32) {
        self.write(r, v).unwrap()
    }

    fn r(&mut self, r: u32) -> u32 {
        self.eth.read(r, !0, self.t)
    }

    fn step(&mut self, n: u64) {
        self.t.0 += n;
        self.eth
            .sync(self.t, &mut self.ram, &mut self.port, &mut self.phy)
            .unwrap();
        assert!(self.eth.valid());
    }

    fn clocks(
        &mut self,
        hz: u64,
        div: u64,
        ready: impl Into<mimop_stm32_common::ip::eth::MacClocks>,
    ) {
        self.eth
            .set_clocks(
                self.t,
                hz,
                div,
                ready,
                &mut self.ram,
                &mut self.port,
                &mut self.phy,
            )
            .unwrap()
    }

    fn restore(&mut self) {
        let b = postcard::to_allocvec(&self.eth).unwrap();
        self.eth = postcard::from_bytes(&b).unwrap();
        assert!(self.eth.valid());
    }

    fn desc(&mut self, a: u32, d: [u32; 4]) {
        for (i, w) in d.into_iter().enumerate() {
            self.ram.write(a + 4 * i as u32, &w.to_le_bytes()).unwrap()
        }
    }

    fn word(&mut self, a: u32) -> u32 {
        let mut b = [0; 4];
        self.ram.read(a, &mut b).unwrap();
        u32::from_le_bytes(b)
    }

    fn tx(&mut self, n: u32, tail: u32) {
        self.w(DMACTXDLAR, TX);
        self.w(DMACTXRLR, n - 1);
        self.w(DMACTXDTPR, tail);
        self.w(DMACTXCR, 1);
    }

    fn rx(&mut self, n: u32, tail: u32, size: u32) {
        self.w(DMACRXDLAR, RX);
        self.w(DMACRXRLR, n - 1);
        self.w(DMACRXDTPR, tail);
        self.w(DMACRXCR, 1 | size << 1);
    }

    fn ready(&mut self, i: u32) {
        self.desc(RX + 16 * i, [0x800 + 256 * i, 0, 0, 0xc1000000]);
    }

    fn push(&mut self, b: Vec<u8>) {
        self.port.push(b).unwrap();
        self.step(0)
    }

    fn incoming(&mut self, b: Vec<u8>) {
        self.push(b);
        self.step(FRAME)
    }
}

#[test]
fn reset_and_mdio_clock_domains() {
    let mut a = Rig::new();
    a.w(MACMDIOAR, 0x2040d);
    a.w(MACMDIODR, 99);
    a.w(MACMDIOAR, 0);
    assert_eq!(a.r(MACMDIOAR), 0x2040d);
    assert_eq!(a.r(MACMDIODR), 0);
    a.step(64 * 102 - 1);
    a.restore();
    a.clocks(HZ, 3, true);
    a.step(2);
    assert_eq!(a.r(MACMDIOAR) & 1, 1);
    a.step(1);
    assert_eq!(a.r(MACMDIODR), 7);
    a.clocks(HZ, 1, true);
    a.w(MACMDIODR, 0x2100);
    a.w(MACMDIOAR, 0x08003805);
    a.step(36 * 4 - 1);
    assert_ne!(a.phy.read(0, a.t), 0x2100);
    a.step(1);
    assert_eq!(a.phy.read(0, a.t), 0x2100);
    a.w(MACMDIOAR, 0x0c20380d);
    a.step(33 * 4);
    assert_eq!(a.r(MACMDIODR), 65535);
    a.clocks(HZ, 1, false);
    a.w(MACCR, MAC);
    a.w(DMAMR, 1);
    a.w(MACCR, MAC);
    a.step(100);
    assert_eq!(a.r(DMAMR), 1);
    assert_eq!(a.r(MACCR), 0x8000);
    assert_eq!(a.r(MACMDIOAR), 0);
    a.clocks(HZ, 1, true);
    a.step(3);
    a.clocks(HZ, 4, true);
    a.step(3);
    assert_eq!(a.r(DMAMR), 1);
    a.step(1);
    assert_eq!(a.r(DMAMR), 0);
}

#[test]
fn hubris_wrap_stop_resume_and_sticky_interrupts() {
    let mut a = Rig::new();
    a.w(MACCR, MAC);
    a.tx(4, TX);
    assert_eq!(a.r(DMACSR), 4);
    a.w(DMACIER, 0x8004);
    assert!(a.eth.irq_line());
    a.w(DMACSR, 4);
    assert!(a.eth.irq_line());
    a.w(DMACSR, 0x8000);
    assert!(!a.eth.irq_line());
    for i in 0..4 {
        a.desc(TX + 16 * i, [1024, 0, 0x8000000e, 0xb000000e]);
        a.w(DMACTXDTPR, TX + (i + 1) % 4 * 16);
    }
    assert_eq!(a.r(DMACSR), 1024);
    a.w(DMACTXCR, 0);
    a.step(FRAME - 1);
    assert_ne!(a.word(TX + 12) >> 31, 0);
    a.step(1);
    assert_eq!(a.r(DMACSR) & 3, 3);
    assert_eq!(a.word(TX + 12), 0x30000000);
    a.w(DMACTXCR, 1);
    a.step(3 * FRAME);
    assert_eq!(a.port.transcript().len(), 4);
    assert_eq!(a.r(DMACCATXDR), TX);
    assert_eq!(a.r(TX_PACKET_COUNT_GOOD), 4);
}

#[test]
fn buffers_stride_fifo_hold_and_wire_rescale() {
    let mut a = Rig::new();
    a.w(DMACCR, 1 << 18);
    a.ram.0[1024..1084].fill(3);
    a.desc(TX, [1024, 1044, 20 << 16 | 20, 0xa000003c]);
    a.desc(TX + 20, [1064, 0, 20, 0x90000000]);
    a.tx(2, 0x20013000);
    assert_ne!(a.r(MTLTXQDR) & 16, 0);
    assert_eq!(a.word(TX + 12) >> 31, 0);
    assert_eq!(a.word(TX + 32) >> 31, 1);
    a.step(100);
    a.w(MACCR, MAC);
    a.step(FRAME / 2);
    a.restore();
    a.clocks(HZ * 2, 2, true);
    a.step(FRAME - 1);
    assert!(a.port.transcript().is_empty());
    a.step(1);
    assert_eq!(a.port.transcript()[0].data, vec![3; 60]);
    assert_eq!(a.r(MTLTXQDR), 0);
    assert_eq!(a.r(DMACSR) & 4, 4);
}

#[test]
fn receive_partial_watchdog_and_last_released_tail() {
    let mut a = Rig::new();
    a.w(MACCR, MAC);
    a.w(MACPFR, 1);
    a.w(DMACRXIWTR, 0x10001);
    a.desc(RX, [1024, 0, 1044, 0x83000000]);
    a.desc(RX + 16, [1064, 0, 1084, 0x83000000]);
    a.rx(2, RX + 16, 20);
    a.incoming(vec![0; 60]);
    assert_eq!(a.word(RX + 12), 0x20000028);
    assert_eq!(a.r(DMACSR) & 0x8c0, 0x880);
    a.restore();
    a.w(DMACRXDTPR, RX);
    assert_eq!(a.word(RX + 28) & 0x30007fff, 0x10000040);
    assert_eq!(a.word(1084), 0x04128908);
    a.step(511);
    a.clocks(HZ, 2, true);
    a.step(1);
    assert_eq!(a.r(DMACSR) & 64, 0);
    a.step(1);
    assert_eq!(a.r(DMACSR) & 0x840, 64);
}

#[test]
fn own_suspension_resumes_on_poll_or_frame() {
    for poll in [false, true] {
        let mut a = Rig::new();
        a.w(MACCR, MAC);
        a.w(MACPFR, 1);
        a.ready(0);
        a.rx(3, 0, 64);
        a.incoming(vec![0; 60]);
        a.incoming(vec![0; 60]);
        assert_ne!(a.r(DMACSR) & 128, 0);
        assert_eq!(a.r(MTLRXQDR) >> 16, 1);
        a.restore();
        a.ready(1);
        a.ready(2);
        if poll {
            a.w(DMACRXDTPR, 0)
        } else {
            a.incoming(vec![0; 60])
        }
        assert_eq!(a.word(RX + 28) >> 31, 0);
        assert_eq!(a.r(MTLRXQDR), 0);
    }
}

#[test]
fn fifo_overflow_irq_and_read_lanes() {
    let mut a = Rig::new();
    a.w(MACCR, MAC);
    a.w(MACPFR, 1);
    a.w(MTLQICSR, 1 << 24);
    for _ in 0..33 {
        a.push(vec![0; 60]);
    }
    a.step(FRAME * 33);
    assert_eq!(a.port.take_lost_frames(), None);
    assert_eq!(a.r(MTLRXQDR) >> 16, 32);
    assert_eq!(a.r(MTLISR), 1);
    assert_eq!(a.r(DMAISR), 1 << 16);
    assert!(a.eth.irq_line());
    a.w(MTLQICSR, 0x1010000);
    assert!(!a.eth.irq_line());
    a.eth.read(MTLRXQMPOCR, 0xff000000, a.t);
    assert_eq!(a.r(MTLRXQMPOCR), 1);
    assert_eq!(a.r(MTLRXQMPOCR), 0);
    a.w(MMC_CONTROL, 4);
    a.eth.read(RX_UNICAST_PACKETS_GOOD, 0xff00, a.t);
    assert_eq!(a.r(RX_UNICAST_PACKETS_GOOD), 33);
    assert_eq!(a.r(RX_UNICAST_PACKETS_GOOD), 0);
}

#[test]
fn fatal_errors_and_flush() {
    let mut a = Rig::new();
    a.w(DMACTXDLAR, 0xffff0000);
    a.w(DMACIER, 0x5000);
    a.w(DMACTXCR, 1);
    assert_eq!(a.r(DMACSR) & 0x75000, 0x75000);
    assert!(a.eth.irq_line());
    a.eth.reset();
    a.w(MACCR, MAC);
    a.w(MACPFR, 1);
    a.desc(RX, [9000, 0, 0, 0x81000000]);
    a.rx(1, 0, 64);
    a.w(DMACRXCR, 0x80000081);
    a.incoming(vec![0; 60]);
    assert_eq!(a.r(DMACSR) >> 19, 4);
    assert_eq!(a.r(DMACMFCR), 1);
    assert_eq!(a.r(MTLRXQDR), 0);
}

#[test]
fn interrupt_modes_and_bulk_equivalence() {
    for mode in 0..3 {
        let mut a = Rig::new();
        a.w(DMAMR, mode << 16);
        a.w(DMACIER, 0x8041);
        a.w(MACCR, MAC);
        a.w(MACPFR, 1);
        for i in 0..8 {
            a.ready(i);
            a.desc(TX + i * 16, [1024, 0, 0x8000003c, 0xb000003c]);
            a.push(vec![i as u8; 60]);
        }
        a.rx(8, 0x1234, 64);
        a.tx(8, 0);
        a.step(21);
        a.restore();
        let mut b = a.clone();
        a.step(8 * FRAME);
        for _ in 0..8 * FRAME {
            b.step(1)
        }
        assert_eq!(
            postcard::to_allocvec(&a.eth).unwrap(),
            postcard::to_allocvec(&b.eth).unwrap()
        );
        assert_eq!(a.ram.0, b.ram.0);
        assert_eq!(a.port.transcript(), b.port.transcript());
        assert_eq!(a.port.transcript().len(), 8);
        assert_eq!(a.eth.irq_line(), mode == 0);
        a.w(DMACSR, 0x8041);
        assert_eq!(a.r(DMACSR) & 0x41, if mode == 2 { 0x41 } else { 0 });
    }
}

#[test]
fn filter_status_and_stripping() {
    for (flags, da, accept, status) in [
        (0, 0, true, 1 << 19),
        (8, 0, false, 0),
        (8, 2, true, 0),
        (1, 2, true, 0),
        (1 << 31, 2, true, 1 << 17),
        (16, 1, true, 0),
        (0, 1, false, 0),
        (32, 255, false, 0),
        (0, 255, true, 0),
        (2, 0, true, 49 << 19 | 1 << 18),
        (0x402, 0, true, 49 << 19 | 1 << 18),
        (0x200, 0, true, 1 << 19),
        (0x300, 0, false, 0),
        (0x80000300, 0, true, 1 << 19 | 1 << 16),
    ] {
        let mut a = Rig::new();
        a.w(MACCR, MAC | 1 << 20);
        a.w(MACPFR, flags);
        a.w(MACHT1R, 1 << 17);
        a.w(MACA1HR, 0x82000000);
        a.w(MACA1LR, 0xff00);
        a.w(MACA3HR, 0xc0000000);
        a.w(MACA3LR, 0);
        a.ready(0);
        a.rx(1, 0, 128);
        let mut frame = vec![0; 60];
        frame[..6].fill(da);
        frame[13] = 12;
        a.incoming(frame);
        assert_eq!(a.port.take_lost_frames(), None);
        assert_eq!(a.word(RX + 12) >> 31 == 0, accept, "{flags:x} {da}");
        if accept {
            assert_eq!(a.word(RX + 8), status);
            assert_eq!(a.word(RX + 12) & 0x7fff, 26);
        }
    }
}

fn ip(v6: bool, p: u8) -> Vec<u8> {
    let h = if v6 { 40 } else { 20 };
    let l = if p == 6 { 20 } else { 8 };
    let mut b = vec![0; 14 + h + l];
    b[12..14].copy_from_slice(if v6 { &[0x86, 0xdd] } else { &[8, 0] });
    if v6 {
        b[14] = 96;
        b[19] = l as u8;
        b[20] = p;
    } else {
        b[14] = 69;
        b[17] = (h + l) as u8;
        b[23] = p;
    }
    b[14 + h] = 8;
    if p == 17 {
        b[19 + h] = 8
    }
    if p == 6 {
        b[26 + h] = 80
    }
    b
}

#[test]
fn checksum_vectors_and_loopback() {
    for (v6, p, off, ck, header, pt) in [
        (false, 17, 6, 0xf7deu16, 0xbad2u16, 1),
        (false, 6, 16, 0xa7e5, 0xbad1, 2),
        (false, 1, 2, 0xf7ff, 0xbae2, 3),
        (true, 17, 6, 0xf7de, 0, 1),
        (true, 6, 16, 0xa7e5, 0, 2),
        (true, 58, 2, 0xf7bd, 0, 3),
    ] {
        let mut a = Rig::new();
        a.w(MACCR, MAC | 0x08201000);
        a.w(MACPFR, 1);
        a.ready(0);
        a.rx(1, 0, 128);
        let b = ip(v6, p);
        a.ram.write(1024, &b).unwrap();
        a.desc(TX, [1024, 0, b.len() as u32, 0xb0030000]);
        a.tx(1, 0);
        a.step(2000);
        let data = &a.port.transcript()[0].data;
        let i = off + if v6 { 54 } else { 34 };
        assert_eq!(data[i..i + 2], ck.to_be_bytes());
        assert_eq!(data[24..26], header.to_be_bytes());
        let n = data.len() as u32;
        assert_eq!(a.word(RX + 4), pt | if v6 { 32 } else { 16 });
        assert_eq!(a.word(RX + 12), 0x3c010000 | n);
    }
}

#[test]
fn ip_errors_and_fragment_options() {
    for flags in [0, 16, 64] {
        let mut a = Rig::new();
        a.w(MACCR, MAC | 1 << 27);
        a.w(MACPFR, 1);
        a.w(MTLRXQOMR, flags);
        a.ready(0);
        a.rx(1, 0, 128);
        let mut b = ip(false, 17);
        a.incoming(b.clone());
        if flags == 0 {
            assert_eq!(a.word(RX + 12) >> 31, 1);
            continue;
        }
        assert_eq!(a.word(RX + 4) & 0x1f, 0x18);
        a.ready(0);
        a.w(DMACRXDTPR, 0);
        b[24..26].copy_from_slice(&0xbad2u16.to_be_bytes());
        b[41] = 1;
        a.incoming(b);
        assert_eq!(a.word(RX + 4), 0x91);
        assert_eq!(a.word(RX + 12) & 0x8000, 0);
    }
    for (mode, fragment, expected) in [
        (0, false, 0),
        (1, false, 0),
        (2, false, 0xf7f7u16),
        (3, false, 0xf7de),
        (3, true, 0),
    ] {
        let mut a = Rig::new();
        a.w(MACCR, MAC);
        let mut b = ip(false, 17);
        b[14] += 1;
        b[17] += 4;
        b[20] = if fragment { 32 } else { 0 };
        b.splice(34..34, [1, 1, 0, 0]);
        a.ram.write(1024, &b).unwrap();
        a.desc(TX, [1024, 0, 46, 0xb0000000 | mode << 16]);
        a.tx(1, 0);
        a.step(FRAME);
        let data = &a.port.transcript()[0].data;
        assert_eq!(data[44..46], expected.to_be_bytes());
        assert_eq!(data[24..26] == [0, 0], mode == 0);
    }
}

#[test]
fn cpc_crc_phy_loopback_and_mismatch() {
    for cpc in 0..4 {
        let mut a = Rig::new();
        a.phy.write(0, 0x6100, a.t).unwrap();
        a.w(MACCR, MAC);
        a.w(MACPFR, 1);
        a.w(MTLRXQOMR, 24);
        a.ready(0);
        a.rx(1, 0, 128);
        a.desc(
            TX,
            [
                1024,
                0,
                if cpc < 2 { 40 } else { 64 },
                0xb0000000 | cpc << 26,
            ],
        );
        a.tx(1, 0);
        a.step(FRAME);
        assert_eq!(a.word(RX + 12) & 0x7fff, if cpc == 1 { 44 } else { 64 });
        assert_eq!(a.r(RX_CRC_ERROR_PACKETS), u32::from(cpc == 2));
        assert!(a.port.transcript().is_empty());
    }
    let mut a = Rig::new();
    a.w(MACCR, 0x2003);
    a.desc(TX, [1024, 0, 60, 0xb0000000]);
    a.tx(1, 0);
    a.step(FRAME * 10);
    assert!(a.port.transcript().is_empty());
    assert_eq!(a.word(TX + 12) >> 31, 0);
}

#[test]
fn unsupported_enables() {
    let mut a = Rig::new();
    for (r, v) in [
        (MACCR, 1 << 11),
        (MACQTXFCR, 1),
        (MACQTXFCR, 2),
        (MACRXFCR, 1),
        (MACCR, 1 << 24),
        (MACCR, 4),
        (MACECR, 1 << 24),
        (MACECR, 1 << 17),
        (MACVTR, 1 << 18),
        (MACVTR, 1 << 20),
        (MACPCSR, 1 << 31),
        (MTLOMR, 2),
        (MMC_CONTROL, 256),
        (DMACTXCR, 16),
        (MACIER, 8),
        (DMACTXCR, 4096),
        (MACCR, 2),
        (MACCR, 1 << 29),
        (MACCR, 1 << 31),
        (MACPFR, 1 << 16),
        (MACPFR, 1 << 20),
        (MACVTR, 1 << 21),
        (MACVIR, 1 << 16),
        (MACIVIR, 1 << 20),
        (MACMDIOAR, 2),
        (MACLCSR, 1 << 16),
        (MACLCSR, 1 << 21),
        (MACVTR, 1 << 25),
        (MACPCSR, 1),
        (MMC_CONTROL, 16),
        (DMAMR, 3 << 16),
        (0xb00, 1),
    ] {
        assert!(a.write(r, v).is_err(), "{r:x}")
    }
    for (r, v) in [(MACQTXFCR, 0xffff00f0), (MACRXFCR, 2)] {
        a.w(r, v);
        assert_eq!(a.r(r), v);
    }
    for (d2, d3) in [
        (1 << 30, 0),
        (1 << 14, 0),
        (0, 1 << 30),
        (0, 1 << 23),
        (0, 1 << 18),
    ] {
        a.eth.reset();
        a.desc(TX, [1024, 0, 60 | d2, 0xb0000000 | d3]);
        a.w(DMACTXDLAR, TX);
        assert!(a.write(DMACTXCR, 1).is_err());
    }
}

#[test]
fn driver_setup_and_flush_while_te_is_clear() {
    let mut a = Rig::new();
    for (reg, value) in [
        (MAC1USTCR, 199),
        (MACCR, 0x08306100),
        (MACECR, 0),
        (MACA0HR, 0x0605),
        (MACA0LR, 0x04030202),
        (MACWTR, 0),
        (MACQTXFCR, 0x01000000),
        (MACRXFCR, 0),
        (MMC_RX_INTERRUPT_MASK, 0x0c020060),
        (MMC_TX_INTERRUPT_MASK, 0x0c20c000),
        (MTLRXQOMR, 32),
        (MTLTXQOMR, 0x70002),
        (DMASBMR, 0x1001),
        (DMACCR, 536),
        (DMACTXCR, 32 << 16),
        (DMACRXCR, 32 << 16 | 3072),
    ] {
        a.w(reg, value);
    }
    assert_eq!(a.r(MACA0HR), 0x80000605);
    a.desc(TX, [1024, 0, 60, 0xb0000000]);
    a.tx(1, 0);
    a.w(MTLTXQOMR, 3);
    assert_eq!(a.r(MTLTXQOMR) & 1, 0);
    assert_eq!(a.r(MTLTXQDR), 0);
    assert_eq!(a.word(TX + 12), 0x3000a000);
    a.w(MACCR, MAC);
    a.step(FRAME);
    assert!(a.port.transcript().is_empty());
    let mut frame = vec![0; 60];
    frame[..6].copy_from_slice(&[2, 2, 3, 4, 5, 6]);
    a.ready(0);
    a.rx(2, RX + 16, 1536);
    a.incoming(frame);
    assert_eq!(a.word(RX + 12) & 0x7fff, 64);
}

#[test]
fn tx_own_requires_poll_and_reload_only_when_stopped() {
    let mut a = Rig::new();
    a.w(MACCR, MAC);
    a.tx(3, 0);
    assert_ne!(a.r(DMACSR) & 4, 0);
    a.w(DMACSR, 4);
    a.desc(TX, [1024, 0, 60, 0xb0000000]);
    a.step(FRAME);
    assert_eq!(a.eth.next_event(), None);
    a.w(DMACTXDTPR, 0);
    assert_eq!(a.r(MACDR), 0x70000);
    a.step(FRAME);
    assert_eq!(a.r(DMACCATXDR), TX + 16);
    a.w(DMACTXDLAR, TX);
    assert_eq!(a.r(DMACCATXDR), TX + 16);
    a.w(DMACTXCR, 0);
    a.w(DMACTXDLAR, TX);
    assert_eq!(a.r(DMACCATXDR), TX);
}

#[test]
fn software_reset_loses_only_the_in_flight_frame() {
    let mut a = Rig::new();
    a.push(vec![0; 60]);
    a.push(vec![0; 60]);
    a.w(DMAMR, 1);
    let lost = a.port.take_lost_frames().unwrap();
    assert_eq!((lost.count, lost.first), (1, a.t));
    assert!(a.port.take_rx().is_some());
}

#[test]
fn rx_deadline_loss_and_restart() {
    let mut a = Rig::new();
    a.w(MACCR, MAC);
    a.w(MACPFR, 1);
    a.ready(0);
    a.ready(1);
    a.rx(2, 0, 128);
    a.push(vec![0; 60]);
    a.step(FRAME / 2);
    a.clocks(HZ * 2, 1, true);
    a.step(FRAME - 1);
    assert_eq!(a.word(RX + 12) >> 31, 1);
    a.step(1);
    assert_eq!(a.r(DMACCARXDR), RX + 16);
    a.w(DMACRXCR, 256);
    assert_ne!(a.r(DMACSR) & 256, 0);
    a.w(DMACRXCR, 257);
    let first = Tick(a.t.0 + FRAME);
    a.clocks(HZ, 1, false);
    a.incoming(vec![0; 60]);
    a.clocks(HZ, 1, true);
    a.w(MACCR, MAC & !1);
    a.incoming(vec![0; 60]);
    a.w(MACCR, MAC);
    a.phy.set_plugged(false, a.t);
    a.incoming(vec![0; 60]);
    let lost = a.port.take_lost_frames().unwrap();
    assert_eq!((lost.count, lost.first), (3, first));
    assert_eq!(a.port.take_lost_frames(), None);
    assert_eq!(a.word(RX + 28) >> 31, 1);
    assert_eq!(a.r(RX_UNICAST_PACKETS_GOOD), 1);
    a.w(MMC_CONTROL, 1);
    a.step(1);
    assert_eq!(a.r(MMC_CONTROL), 0);
    assert_eq!(a.r(RX_UNICAST_PACKETS_GOOD), 0);
}

#[test]
fn rx_ioc_from_first_buffer_cancels_watchdog() {
    let mut a = Rig::new();
    a.w(MACCR, MAC);
    a.w(MACPFR, 1);
    a.w(DMACRXIWTR, 20);
    for i in 0..4 {
        a.desc(
            RX + i * 16,
            [
                1024 + 32 * i,
                0,
                0,
                if i == 2 { 0xc1000000 } else { 0x81000000 },
            ],
        );
    }
    a.rx(4, 0, 32);
    a.incoming(vec![0; 60]);
    assert_eq!(a.r(DMACSR) & 0x840, 0x800);
    a.incoming(vec![0; 60]);
    assert_eq!(a.r(DMACSR) & 0x840, 64);
    assert_eq!(a.eth.next_event(), None);
}

#[test]
fn descriptor_error_and_rx_buffer_bus_fault() {
    let mut a = Rig::new();
    a.w(MACCR, MAC);
    a.w(MACPFR, 1);
    a.desc(RX, [!0, 0, 0, 0xc1000000]);
    a.ready(1);
    a.rx(2, 0, 128);
    a.incoming(vec![0; 60]);
    assert_eq!(a.r(DMACSR) & 0x3040, 0x2040);
    assert_eq!(a.word(RX + 12), 0x60000000);
    assert_eq!(a.word(RX + 28) >> 31, 0);
    a.w(DMACSR, !0);
    a.ready(0);
    a.w(DMACRXDTPR, 0);
    a.ram.0.truncate(0x810);
    a.incoming(vec![0; 60]);
    assert_eq!(a.r(DMACSR) >> 19, 4);
    assert_eq!(a.word(RX + 12) >> 31, 1);
}

#[test]
fn mac_control_packet_policy() {
    for (pcf, opcode, pass) in [
        (0, 2, false),
        (1, 1, false),
        (1, 2, true),
        (2, 1, true),
        (3, 1, false),
    ] {
        let mut a = Rig::new();
        a.w(MACCR, MAC);
        a.w(MACPFR, pcf << 6);
        a.ready(0);
        a.rx(1, 0, 128);
        let mut b = vec![0; 60];
        b[12..16].copy_from_slice(&[0x88, 8, 0, opcode]);
        a.incoming(b);
        assert_eq!(a.word(RX + 12) >> 31 == 0, pass);
        if pass {
            assert_eq!(a.word(RX + 4), u32::from(opcode) << 16);
            assert_eq!(a.word(RX + 12) & 0x04070000, 0x04060000);
        }
    }
}

#[test]
fn fatal_error_blocks_all_bus_access_until_ack() {
    let mut a = Rig::new();
    a.w(MACCR, MAC);
    a.w(MACPFR, 1);
    a.ready(0);
    a.rx(2, 0, 64);
    a.desc(TX, [9000, 0, 60, 0xb0000000]);
    a.tx(2, 0);
    assert_eq!(a.r(DMACSR) >> 16, 5);
    a.w(DMACRXCR, 129);
    a.incoming(vec![0; 60]);
    assert_eq!(a.word(RX + 12) >> 31, 1);
    a.w(DMACSR, 1 << 12);
    a.w(DMACRXCR, 129);
    assert_eq!(a.word(RX + 12) >> 31, 0);
}

#[test]
fn rx_suspends_on_start_or_immediate_lookahead() {
    for owned in [false, true] {
        let mut a = Rig::new();
        a.w(MACCR, MAC);
        a.w(MACPFR, 1);
        a.w(DMACIER, 0x4080);
        if owned {
            a.ready(0);
        }
        a.rx(2, 0, 64);
        if owned {
            assert!(!a.eth.irq_line());
            a.incoming(vec![0; 60]);
        }
        assert_eq!(a.r(DMADSR) & 0xf00, 0x400);
        assert_eq!(a.r(DMACSR) & 0x4080, 0x4080);
        assert!(a.eth.irq_line());
        a.w(DMACSR, 0x4080);
        a.restore();
        a.w(DMACRXDTPR, 0);
        a.incoming(vec![0; 60]);
        assert!(!a.eth.irq_line());
        a.w(DMACRXCR, 0);
        a.w(DMACRXCR, 129);
        assert!(a.eth.irq_line());
    }
}

#[test]
fn rx_tail_signals_once_until_released() {
    let mut a = Rig::new();
    a.w(MACCR, MAC);
    a.w(MACPFR, 1);
    for i in 0..3 {
        a.ready(i);
    }
    a.rx(4, RX + 48, 64);
    for _ in 0..3 {
        assert_eq!(a.r(DMACSR) & 128, 0);
        a.incoming(vec![0; 60]);
    }
    assert_eq!(a.r(DMACSR) & 128, 128);
    assert_eq!(a.r(DMADSR) & 0xf00, 0x400);
    a.w(DMACSR, 128);
    a.ready(3);
    a.restore();
    a.incoming(vec![0; 60]);
    a.w(DMACRXDTPR, RX + 48);
    assert_eq!(a.r(MTLRXQDR) >> 16, 1);
    assert_eq!(a.r(DMACSR) & 128, 0);
    a.w(DMACRXDTPR, RX);
    assert_eq!(a.word(RX + 60) & 0x80007fff, 64);
    assert_eq!(a.r(MTLRXQDR), 0);
    assert_eq!(a.r(DMACSR) & 128, 128);
}

#[test]
fn rx_lookahead_fault() {
    let mut a = Rig::new();
    a.w(MACCR, MAC);
    a.w(MACPFR, 1);
    a.desc(RX, [128, 0, 0, 0x81000000]);
    a.ram.0.truncate(RX as usize + 16);
    a.rx(2, 0, 64);
    a.incoming(vec![0; 60]);
    assert_eq!(a.r(DMACSR) >> 19, 7);
    assert_ne!(a.r(DMACSR) & 4096, 0);
}

#[test]
fn rx_checksum_ipv6_extension_and_ipv4_fragment() {
    for (mut b, status) in [(ip(true, 17), 0x21), (ip(false, 17), 0x50)] {
        if b[12] == 8 {
            b[20] = 32;
            b[24..26].copy_from_slice(&0x9ad2u16.to_be_bytes());
        } else {
            b[19] = 16;
            b[20] = 0;
            b[60..62].copy_from_slice(&0xf7deu16.to_be_bytes());
            b.splice(54..54, [17, 0, 0, 0, 0, 0, 0, 0]);
        }
        let mut a = Rig::new();
        a.w(MACCR, MAC | 1 << 27);
        a.w(MACPFR, 1);
        a.ready(0);
        a.rx(1, 0, 128);
        a.push(b);
        a.step(2000);
        assert_eq!(a.word(RX + 4), status);
    }
}

#[test]
fn byte_lane_writes_and_mmc_freeze() {
    let mut a = Rig::new();
    a.w(MACCR, MAC);
    a.w(MACPFR, 1);
    a.eth
        .write(MACCR, !12, 0xff, a.t, &mut a.ram, &mut a.port, &mut a.phy)
        .unwrap();
    assert_eq!(a.r(MACCR), MAC | 0x8073);
    a.w(MMC_CONTROL, 8);
    a.incoming(vec![0; 60]);
    assert_eq!(a.r(RX_UNICAST_PACKETS_GOOD), 0);
}

#[test]
fn tagged_receive_status_preserves_tag_and_fcs() {
    let mut a = Rig::new();
    a.w(MACCR, MAC);
    a.w(MACPFR, 1);
    a.w(MACVTR, 1 << 24);
    a.ready(0);
    a.rx(1, 0, 128);
    let mut b = vec![0; 60];
    b[12..18].copy_from_slice(&[0x81, 0, 0x12, 0x34, 8, 0]);
    a.incoming(b);
    assert_eq!(a.word(RX), 0x1234);
    assert_eq!(a.word(RX + 12), 0x3a040040);
    assert_eq!(a.word(0x80c), 0x34120081);
}

#[test]
fn receive_watchdog_mask_and_read_clear() {
    let mut a = Rig::new();
    a.w(MACCR, MAC | 0x21000);
    a.w(MACPFR, 1);
    a.desc(TX, [1024, 0, 2052, 0xb0000000]);
    a.tx(1, 0);
    a.step(40000);
    assert_eq!(a.r(MACISR), 1 << 14);
    assert!(!a.eth.irq_line());
    a.w(MACIER, 1 << 14);
    assert_eq!(a.r(DMAISR), 1 << 17);
    assert!(a.eth.irq_line());
    a.eth.read(MACRXTXSR, 255, a.t);
    assert!(a.eth.irq_line());
    assert_eq!(a.r(MACRXTXSR), 256);
    assert!(!a.eth.irq_line());
    assert_ne!(a.r(DMACSR) & 512, 0);
}

#[test]
fn invalid_saved_registers() {
    let mut state = serde_json::to_value(Rig::new().eth).unwrap();
    state["r"][0] = serde_json::json!(0);
    assert!(!serde_json::from_value::<Eth>(state).unwrap().valid());
}

#[test]
fn descriptor_writeback_fault_keeps_ownership() {
    struct ReadOnly(Ram);
    impl Memory for ReadOnly {
        fn read(&mut self, a: u32, b: &mut [u8]) -> Result<(), ()> {
            self.0.read(a, b)
        }
        fn write(&mut self, _: u32, _: &[u8]) -> Result<(), ()> {
            Err(())
        }
    }
    let mut a = Rig::new();
    a.w(MACCR, MAC);
    a.desc(TX, [1024, 0, 60, 0xb0000000]);
    a.tx(1, 0);
    let mut mem = ReadOnly(a.ram.clone());
    a.eth
        .sync(Tick(START + FRAME), &mut mem, &mut a.port, &mut a.phy)
        .unwrap();
    assert_eq!(a.r(DMACSR) >> 16, 6);
    a.ram = mem.0;
    assert_eq!(a.word(TX + 12), 0xb0000000);
}

#[test]
fn rx_tail_cannot_retract_the_descriptor_already_acquired() {
    let mut a = Rig::new();
    a.w(MACCR, MAC);
    a.w(MACPFR, 1);
    for i in 0..4 {
        a.ready(i);
    }
    a.rx(4, RX + 48, 64);
    for i in 0..9 {
        let slot = i % 4;
        a.incoming(vec![0; 60]);
        assert_eq!(a.word(RX + 16 * slot + 12) >> 31, 0);
        a.ready(slot);
        a.w(DMACRXDTPR, RX + 16 * ((slot + 1) % 4));
    }
}

#[test]
fn transmit_jabber_boundaries() {
    for (mode, limit) in [(0, 2048), (1 << 16, 10240), (1 << 17, 16383)] {
        for extra in 0..=1 {
            let mut a = Rig::new();
            a.ram.0.resize(18000, 0);
            a.w(MACCR, MAC | mode | 0x1000);
            a.w(MACPFR, 1);
            a.desc(TX, [1024, 1024 + limit, limit | (extra << 16), 0xb0000000]);
            a.w(DMACTXDLAR, TX);
            let start = a.write(DMACTXCR, 1);
            if limit + extra > 16383 {
                assert!(start.is_err());
                assert!(a.write(DMACTXDTPR, 0).is_err());
                assert_eq!(a.eth.next_event(), None);
                continue;
            }
            start.unwrap();
            a.step(u64::from(limit + 24) * 16 - 1);
            assert_eq!(a.word(TX + 12) >> 31, 1);
            a.restore();
            a.step(1);
            a.restore();
            assert_eq!(a.word(TX + 12), 0x30000000 | (extra * 0xc000));
            assert_eq!(a.port.transcript().len(), (1 - extra) as usize);
            assert_eq!(a.r(TX_PACKET_COUNT_GOOD), 1 - extra);
            assert_eq!(a.r(RX_CRC_ERROR_PACKETS), extra);
            assert_eq!(a.r(MACISR) & 8192, extra << 13);
            assert!(!a.eth.irq_line());
            a.w(MACIER, 8192);
            a.eth.read(MACRXTXSR, 0xff00, a.t);
            assert_eq!(a.eth.irq_line(), extra != 0);
            assert_eq!(a.r(MACRXTXSR), extra);
            assert!(!a.eth.irq_line());
        }
    }
}

#[test]
fn receive_crc_check_disabled() {
    let mut a = Rig::new();
    a.w(MACCR, MAC | 0x1000);
    a.w(MACECR, 1 << 16);
    a.w(MACPFR, 1);
    a.ready(0);
    a.rx(1, 0, 64);
    a.desc(TX, [1024, 0, 64, 0xb8000000]);
    a.tx(1, 0);
    a.step(FRAME);
    assert_eq!(a.word(RX + 12) & 0x8100ffff, 64);
    assert_eq!(a.r(RX_CRC_ERROR_PACKETS), 0);
    assert_eq!(a.r(RX_UNICAST_PACKETS_GOOD), 1);
}

#[test]
fn tx_clock_loss_freezes_wire_until_resume() {
    let mut a = Rig::new();
    a.w(MACCR, MAC);
    a.desc(TX, [1024, 0, 60, 0xb0000000]);
    a.tx(1, 0);
    a.step(FRAME / 2);
    let gated = mimop_stm32_common::ip::eth::MacClocks {
        tx: false,
        rx: true,
    };
    a.clocks(HZ, 1, gated);
    assert_eq!(a.eth.next_event(), None);
    a.restore();
    a.w(DMACTXCR, 0);
    a.w(MTLTXQOMR, 1);
    // No wire time elapses at the intermediate, non-integral rate.
    a.clocks(HZ / 5, 1, gated);
    a.clocks(HZ * 2, 1, gated);
    a.eth.skip_gated_interval(FRAME);
    a.step(3 * FRAME);
    assert_eq!(a.r(MACDR), 0x70000);
    assert_eq!(a.r(MTLTXQDR), 0x10012);
    assert_eq!(a.r(DMADSR), 0x2000);
    let mut reset = a.clone();
    reset.w(DMAMR, 1);
    reset.restore();
    reset.clocks(HZ, 1, true);
    reset.step(4);
    assert_eq!(reset.eth.next_event(), None);
    assert_eq!(reset.r(MACDR), 0);
    a.clocks(HZ * 2, 1, true);
    a.step(100);
    a.clocks(HZ * 2, 1, gated);
    a.step(FRAME);
    a.restore();
    a.clocks(HZ, 1, true);
    a.step(FRAME / 2 - 51);
    assert_eq!(a.word(TX + 12) >> 31, 1);
    a.step(1);
    assert_eq!(a.word(TX + 12) >> 31, 0);
    assert_eq!(a.r(DMACSR) & 2, 2);
    assert!(a.port.transcript().is_empty());
}

#[test]
fn frozen_tx_requires_a_disconnected_in_flight_frame() {
    let mut a = Rig::new();
    a.w(MACCR, MAC);
    a.desc(TX, [1024, 0, 60, 0xb0000000]);
    a.tx(1, 0);
    a.clocks(HZ, 1, false);
    for (field, value) in [
        ("descriptor", serde_json::Value::Null),
        ("connected", serde_json::json!(true)),
        ("end", serde_json::json!(START + FRAME)),
        ("remaining", serde_json::Value::Null),
    ] {
        let mut state = serde_json::to_value(&a.eth).unwrap();
        state["tx"][field] = value;
        assert!(serde_json::from_value::<Eth>(state).is_ok_and(|e| !e.valid()));
    }
}

#[test]
fn jabber_limit_applies_when_mac_starts() {
    let mut a = Rig::new();
    a.desc(TX, [1024, 0, 2049, 0xb0000000]);
    a.tx(1, 0);
    a.restore();
    a.w(MACCR, MAC | (1 << 16));
    a.step(40000);
    assert_eq!(a.r(TX_PACKET_COUNT_GOOD), 1);
    assert_eq!(a.word(TX + 12), 0x30000000);
}
