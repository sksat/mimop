use super::{Eth, reg::*};
use essiun_core::time::Tick;

pub(super) const TI: u32 = 1;
pub(super) const RI: u32 = 64;
pub(super) const ERI: u32 = 1 << 11;
pub(super) const FBE: u32 = 1 << 12;
const NORMAL: u32 = TI | 4 | RI | ERI;
const ABNORMAL: u32 = 0x3782;
const NIS: u32 = 1 << 15;
const AIS: u32 = 1 << 14;

#[test]
fn mmc_threshold_mask_and_ack() {
    let mut e = Eth::new(1, 1, true);
    e.r[TX_PACKET_COUNT_GOOD] = 0x7fffffff;
    e.r[MMC_TX_INTERRUPT_MASK] = 1 << 21;
    e.count(TX_PACKET_COUNT_GOOD);
    assert!(!e.irq_line());
    e.r[MMC_TX_INTERRUPT_MASK] = 0;
    assert_eq!(e.read(MACISR, !0, Tick(0)), 0x500);
    assert!(e.irq_line());
    e.read(TX_PACKET_COUNT_GOOD, 0xff00, Tick(0));
    assert!(e.irq_line());
    e.read(TX_PACKET_COUNT_GOOD, 255, Tick(0));
    assert!(!e.irq_line());
}

fn counter(reg: u32) -> (u32, u32) {
    match reg {
        TX_PACKET_COUNT_GOOD => (MMC_TX_INTERRUPT, 1 << 21),
        RX_UNICAST_PACKETS_GOOD => (MMC_RX_INTERRUPT, 1 << 17),
        RX_CRC_ERROR_PACKETS => (MMC_RX_INTERRUPT, 1 << 5),
        _ => unreachable!(),
    }
}

impl Eth {
    pub(super) fn signal(&mut self, bits: u32) {
        if self.r[DMAMR] >> 16 == 2 {
            self.repeat |= bits & self.r[DMACSR] & (TI | RI);
        }
        if bits & RI != 0 {
            self.watchdog = None;
            self.r[DMACSR] &= !ERI;
        }
        self.r[DMACSR] |= bits;
        // RM0433 §58.11.2 p.2931 Fig.819. Summary enables gate the line after latching.
        let mut pending = self.r[DMACSR] & self.r[DMACIER];
        if self.r[DMAMR] >> 16 != 0 {
            pending &= !(TI | RI);
        }
        if pending & NORMAL != 0 {
            self.r[DMACSR] |= NIS;
        }
        if pending & ABNORMAL != 0 {
            self.r[DMACSR] |= AIS;
        }
    }

    pub(super) fn ack(&mut self, bits: u32) {
        self.r[DMACSR] = (self.r[DMACSR] & !bits) | (self.repeat & bits);
        self.repeat &= !bits;
        if bits & FBE != 0 {
            self.r[DMACSR] &= 0xffff;
        }
        self.signal(0);
    }

    pub(super) fn received(&mut self, now: Tick, ioc: bool) {
        let timer = self.r[DMACRXIWTR];
        if ioc {
            self.signal(RI)
        } else if timer & 255 != 0 && self.watchdog.is_none() && self.r[DMACSR] & RI == 0 {
            self.watchdog = Some(self.after(now, (timer & 255) << (8 + (timer >> 16))));
        }
    }

    pub(super) fn count(&mut self, reg: u32) {
        if self.r[MMC_CONTROL] & 8 != 0 {
            return;
        }
        let (status, bit) = counter(reg);
        let value = self.r[reg].wrapping_add(1);
        if value == 0 || value == 0x80000000 {
            self.r[status] |= bit;
        }
        if value != 0 || self.r[MMC_CONTROL] & 2 == 0 {
            self.r[reg] = value;
        }
    }

    pub(super) fn read_counter(&mut self, reg: u32) {
        let (status, bit) = counter(reg);
        self.r[status] &= !bit;
        if self.r[MMC_CONTROL] & 4 != 0 {
            self.r[reg] = 0;
        }
    }

    pub(super) fn mac_irq(&self) -> u32 {
        let rx = self.r[MMC_RX_INTERRUPT] & !self.r[MMC_RX_INTERRUPT_MASK] != 0;
        let tx = self.r[MMC_TX_INTERRUPT] & !self.r[MMC_TX_INTERRUPT_MASK] != 0;
        ((self.r[MACRXTXSR] & 256) << 6)
            | ((self.r[MACRXTXSR] & 1) << 13)
            | (u32::from(rx || tx) << 8)
            | (u32::from(rx) << 9)
            | (u32::from(tx) << 10)
    }

    pub(super) fn mtl_irq(&self) -> u32 {
        let q = self.r[MTLQICSR];
        u32::from(q & (q >> 8) & 0x10001 != 0)
    }

    pub(super) fn dma_irq(&self) -> u32 {
        let channel = self.r[DMACSR] & self.r[DMACIER] & (NIS | AIS) != 0;
        u32::from(channel)
            | (self.mtl_irq() << 16)
            | (u32::from(self.mac_irq() & (self.r[MACIER] | 0x700) != 0) << 17)
    }

    pub fn irq_line(&self) -> bool {
        self.dma_irq() != 0
    }
}
