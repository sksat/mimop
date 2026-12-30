use super::{
    Eth, Memory,
    dma::{Direction::*, Ring},
    interrupts::FBE,
    reg::{self, *},
};
use mimop_core::time::Tick;
use mimop_peripheral_ip::ethernet::{EthernetPort, Lan8742a};

impl Eth {
    pub fn poll_value(&self, off: u32) -> Option<u32> {
        match off {
            DMADSR => Some(self.dma_status()),
            MACMDIOAR | DMAMR => Some(self.r[off]),
            _ => None,
        }
    }
    fn dma_status(&self) -> u32 {
        let tx = if self.tx.descriptor.is_some() {
            2
        } else if self.r[DMACTXCR] & 1 == 0 {
            0
        } else {
            6
        };
        let rx = if self.r[DMACRXCR] & 1 == 0 {
            0
        } else if self.rings[1].suspended {
            4
        } else {
            3
        };
        (tx << 12) | (rx << 8)
    }

    pub fn read(&mut self, off: u32, lanes: u32, _now: Tick) -> u32 {
        if !Self::implemented(off) {
            return 0;
        }
        let value = self.r[off];
        match off {
            DMAISR => return self.dma_irq(),
            MTLISR => return self.mtl_irq(),
            MACISR => return self.mac_irq(),
            DMADSR => return self.dma_status(),
            MACDR => {
                return (u32::from(self.tx.busy()) * 0x70000)
                    | u32::from(self.rx.is_some() && self.r[MACCR] & 1 != 0);
            }
            MTLTXQDR => {
                return if self.tx.descriptor.is_some() {
                    0x10010 | (u32::from(self.tx.busy()) << 1)
                } else {
                    0
                };
            }
            MTLRXQDR => {
                return (self.fifo.len() as u32) << 16
                    | match self.fifo_size() {
                        0 => 0,
                        2048 => 48,
                        _ => 16,
                    };
            }
            MACRXTXSR => self.r[off] &= !lanes,
            MTLRXQMPOCR => {
                if lanes & 255 != 0 {
                    self.r[off] &= !0xffff;
                }
                if lanes & 0xff0000 != 0 {
                    self.r[off] &= 0xffff;
                }
            }
            DMACMFCR | MTLTXQUR if lanes & 255 != 0 => self.r[off] = 0,
            RX_CRC_ERROR_PACKETS | RX_UNICAST_PACKETS_GOOD | TX_PACKET_COUNT_GOOD
                if lanes & 255 != 0 =>
            {
                self.read_counter(off)
            }
            _ => (),
        }
        value
    }

    pub fn write(
        &mut self,
        off: u32,
        value: u32,
        lanes: u32,
        now: Tick,
        m: &mut impl Memory,
        port: &mut EthernetPort,
        phy: &mut Lan8742a,
    ) -> Result<(), &'static str> {
        self.sync(now, m, port, phy)?;
        // RM0433 §58.11.2 p.2919 requires SWR=0 before reprogramming any register, including MDIO.
        if self.r[DMAMR] & 1 != 0 || matches!(off, MACMDIOAR | MACMDIODR) && self.mdio.is_some() {
            return Ok(());
        }
        let bits = value & lanes;
        if off == MACTSCR && bits & 1 != 0 {
            return Err("ETH timestamp enable");
        }
        if !Self::implemented(off) {
            return Err("ETH unsupported register");
        }
        let mask = Self::writable_mask(off);
        let old = self.r[off];
        let mut v = crate::ip::merge(old, value, lanes, mask);
        if matches!(off, DMACTXCR | DMACRXCR) && self.r[DMACSR] & FBE != 0 {
            v &= !1;
        }
        reg::check(off, v)?;
        match off {
            DMAMR if v & 1 != 0 => {
                self.disconnect_wire(now, port);
                self.reset();
                self.r[DMAMR] = 1;
                // Four HCLKs approximate reset propagation once all active clocks are present.
                if self.clocks.ready() {
                    self.swr = Some(self.after(now, 4));
                } else {
                    self.paused_reset = 4;
                }
                return Ok(());
            }
            MACMDIOAR if v & 1 != 0 => {
                self.begin_mdio(now, v)?;
                self.mdio_connected = m.mdio_connected();
            }
            DMACSR => {
                self.ack(bits & mask);
                return Ok(());
            }
            MTLQICSR => {
                self.r[off] = (v & 0x01000100) | (old & 0x10001 & !bits);
                return Ok(());
            }
            DMACTXDLAR if self.r[DMACTXCR] & 1 != 0 => return Ok(()),
            DMACRXDLAR if self.r[DMACRXCR] & 1 != 0 => return Ok(()),
            _ => (),
        }
        self.r[off] = v;
        match off {
            DMACIER => self.signal(0),
            DMACRXIWTR if v & 255 == 0 => self.watchdog = None,
            MMC_CONTROL if bits & 1 != 0 => {
                for r in [
                    TX_PACKET_COUNT_GOOD,
                    RX_UNICAST_PACKETS_GOOD,
                    RX_CRC_ERROR_PACKETS,
                    MMC_RX_INTERRUPT,
                    MMC_TX_INTERRUPT,
                ] {
                    self.r[r] = 0;
                }
                self.r[off] &= !16;
                self.counters = Some(self.after(now, 1));
            }
            MTLOMR => {
                if v & 0x300 != 0 {
                    let preset = if v & 512 != 0 { 0 } else { 0x7f0 };
                    self.r[MTLTXQUR] = preset;
                    self.r[MTLRXQMPOCR] = preset * 0x10001;
                    self.r[off] &= !0x300;
                }
            }
            MTLTXQOMR if v & 1 != 0 => {
                self.r[off] &= !1;
                if self.tx.descriptor.is_some() && !self.tx.busy() {
                    self.finish_tx(m, true);
                    self.fetch(now, m)?;
                }
            }
            DMACTXDLAR => {
                self.r[DMACCATXDR] = v;
                self.rings[0] = Ring::default();
            }
            DMACRXDLAR => {
                self.r[DMACCARXDR] = v;
                self.rings[1] = Ring::default();
            }
            DMACTXCR if old & 1 != 0 && v & 1 == 0 => {
                if self.tx.descriptor.is_none() {
                    self.signal(2);
                }
            }
            DMACTXDTPR | DMACTXCR if off == DMACTXDTPR || old & 1 == 0 && v & 1 != 0 => {
                self.poll(Tx, false);
                self.fetch(now, m)?;
            }
            MACCR => self.fetch(now, m)?,
            DMACRXDTPR | DMACRXCR => {
                if off == DMACRXCR && v & 1 == 0 && old & 1 != 0 {
                    self.signal(256);
                }
                if off == DMACRXDTPR || v & 1 != 0 && old & 1 == 0 {
                    self.poll(Rx, off == DMACRXDTPR && self.r[DMACRXCR] & 1 != 0);
                    self.drain(now, m);
                }
                self.flush_rx();
            }
            _ => (),
        }
        Ok(())
    }
}
