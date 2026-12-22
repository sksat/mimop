use super::{Eth, checksum, interrupts::*, reg::*};
use essiun_core::time::Tick;
use serde::{Deserialize, Serialize};

#[allow(clippy::result_unit_err)]
pub trait Memory {
    fn mdio_connected(&self) -> bool {
        true
    }
    fn tx_connected(&self) -> bool {
        true
    }
    fn rx_connected(&self) -> bool {
        true
    }

    fn read(&mut self, addr: u32, data: &mut [u8]) -> Result<(), ()>;
    fn write(&mut self, addr: u32, data: &[u8]) -> Result<(), ()>;
}

const TX_IOC: u32 = 1 << 31;
const FD: u32 = 1 << 29;
const LD: u32 = 1 << 28;
const RX_IOC: u32 = 1 << 30;

#[derive(Clone, Default, Debug, Serialize, Deserialize)]
pub(super) struct Transmit {
    pub data: Vec<u8>,
    pub descriptor: Option<u32>,
    control: u32,
    pub status: u32,
    ioc: bool,
    pub fcs: u32,
    pub start: Tick,
    pub connected: bool,
    pub end: Option<Tick>,
    pub speed: u16,
    // Preserve the original tick rate so changes while frozen incur no rounding.
    pub remaining: Option<(u64, u64)>,
}

impl Transmit {
    pub(super) fn busy(&self) -> bool {
        self.end.is_some() || self.remaining.is_some()
    }

    pub(super) fn valid(&self, clock: bool) -> bool {
        self.data.len() <= 32767
            && (!self.connected || self.end.is_some())
            && (!self.busy() || self.descriptor.is_some() && matches!(self.speed, 10 | 100))
            && match (self.end, self.remaining) {
                (None, None) => self.speed == 0,
                (Some(end), None) => clock && self.start <= end,
                (None, Some((ticks, hz))) => !clock && ticks != 0 && hz != 0,
                _ => false,
            }
    }

    fn prepare(&mut self) -> Result<(), &'static str> {
        let cpc = self.control >> 26 & 3;
        let supplied = if cpc >= 2 {
            let n = self.data.len().checked_sub(4).ok_or("ETH Tx missing FCS")?;
            let crc = u32::from_le_bytes(self.data[n..].try_into().unwrap());
            self.data.truncate(n);
            crc
        } else {
            0
        };
        let errors = checksum::offload(&mut self.data, Some(self.control >> 16 & 3));
        if errors & checksum::HEADER != 0 {
            self.status |= 0x8001;
        }
        if errors & checksum::PAYLOAD != 0 {
            self.status |= 0x9000;
        }
        if cpc == 0 {
            self.data.resize(self.data.len().max(60), 0);
        }
        self.fcs = if cpc == 2 {
            supplied
        } else {
            checksum::crc(&self.data)
        };
        Ok(())
    }

    fn check_jabber(&mut self, mac: u32) -> Result<(), &'static str> {
        // RM0433 pp.2951, 2901. A jabbered frame has no valid trailer on either loopback path.
        if mac & (1 << 17) != 0 {
            return if self.data.len() > 16383 {
                Err("ETH Tx exceeds 16383 bytes with jabber disabled")
            } else {
                Ok(())
            };
        }
        let limit = if mac & (1 << 16) != 0 { 10240 } else { 2048 };
        if self.data.len() > limit {
            self.data.truncate(limit);
            self.status |= 0xc000;
            self.fcs = !checksum::crc(&self.data);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub(super) struct Ring {
    left: u32,
    pub suspended: bool,
}

impl Ring {
    pub(super) fn valid(&self) -> bool {
        self.left <= 1024
    }
}

#[derive(Clone, Copy)]
pub(super) enum Direction {
    Tx,
    Rx,
}
use Direction::*;
impl Direction {
    fn registers(self) -> (u32, u32, u32, u32) {
        match self {
            Tx => (DMACTXDLAR, DMACTXDTPR, DMACTXRLR, DMACCATXDR),
            Rx => (DMACRXDLAR, DMACRXDTPR, DMACRXRLR, DMACCARXDR),
        }
    }
}

impl Eth {
    fn stride(&self) -> u32 {
        16 + 4 * (self.r[DMACCR] >> 18)
    }

    pub(super) fn poll(&mut self, d: Direction, running: bool) {
        let (base, tail, len, cur) = d.registers();
        let stride = self.stride();
        let count = (self.r[len] & 1023) + 1;
        let distance = self.r[tail].wrapping_sub(self.r[base]);
        let pos = self.r[cur].wrapping_sub(self.r[base]) / stride;
        // Only an in-ring descriptor can delimit a shorter burst. Embassy also uses stack addresses.
        let mut left = if distance.is_multiple_of(stride) && distance / stride < count {
            (distance / stride + count - pos % count) % count
        } else {
            count
        };
        // RM0433 §58.4.1 p.2788, steps 3 and 10. Rx already holds the
        // next owned descriptor while waiting for a packet. A new tail at
        // that slot therefore delimits the next lap, not an empty ring.
        let ring = &mut self.rings[d as usize];
        if !running {
            ring.suspended = false;
        } else if left == 0 && !ring.suspended {
            left = count;
        }
        ring.left = left;
    }

    fn advance(&mut self, d: Direction) {
        let (base, _, len, cur) = d.registers();
        let stride = self.stride();
        self.r[cur] = if self.r[cur].wrapping_sub(self.r[base]) >= stride * (self.r[len] & 1023) {
            self.r[base]
        } else {
            self.r[cur].wrapping_add(stride)
        };
        let ring = &mut self.rings[d as usize];
        ring.left -= 1;
    }

    fn fault(&mut self, d: Direction, code: u32) {
        let shift = match d {
            Tx => 16,
            Rx => 19,
        };
        self.r[DMACSR] |= code << shift;
        self.r[DMACTXCR] &= !1;
        self.r[DMACRXCR] &= !1;
        self.tx = Transmit::default();
        self.signal(FBE);
        self.flush_rx();
    }

    fn descriptor(&mut self, d: Direction, m: &mut impl Memory) -> Option<[u32; 4]> {
        let (_, _, _, cur) = d.registers();
        let ring = self.rings[d as usize];
        let mut bytes = [0; 16];
        if ring.left != 0 {
            if m.read(self.r[cur], &mut bytes).is_err() {
                self.fault(d, 7);
                return None;
            }
            if bytes[15] & 128 != 0 {
                self.rings[d as usize].suspended = false;
                return Some(std::array::from_fn(|i| {
                    u32::from_le_bytes(bytes[4 * i..4 * i + 4].try_into().unwrap())
                }));
            }
        }
        self.rings[d as usize].suspended = true;
        match d {
            Tx => self.signal(4),
            // RBU is edge-triggered even if firmware acknowledges it before releasing a buffer.
            Rx if !ring.suspended => self.signal(128),
            _ => (),
        }
        None
    }

    fn close_tx(&mut self, m: &mut impl Memory, addr: u32, status: u32, ioc: bool) -> bool {
        if m.write(addr.wrapping_add(12), &status.to_le_bytes())
            .is_err()
        {
            self.fault(Tx, 6);
            return false;
        }
        if ioc {
            self.signal(TI);
        }
        true
    }

    pub(super) fn finish_tx(&mut self, m: &mut impl Memory, flush: bool) {
        let tx = std::mem::take(&mut self.tx);
        if let Some(addr) = tx.descriptor {
            let flags = if flush { tx.status | 0xa000 } else { tx.status };
            self.close_tx(m, addr, flags, tx.ioc);
        }
        if self.r[DMACTXCR] & 1 == 0 {
            self.signal(2);
        }
    }

    pub(super) fn fetch(&mut self, now: Tick, m: &mut impl Memory) -> Result<(), &'static str> {
        while self.r[DMACTXCR] & 1 != 0 && self.tx.descriptor.is_none() && !self.rings[0].suspended
        {
            let Some([a, b, lengths, control]) = self.descriptor(Tx, m) else {
                break;
            };
            if control & (1 << 30) != 0 {
                return Err("ETH Tx context descriptor");
            }
            if lengths & 1 << 30 != 0 {
                return Err("ETH Tx timestamp");
            }
            if lengths & 0xc000 != 0 {
                return Err("ETH Tx VLAN tag");
            }
            if control & 0x03800000 != 0 {
                return Err("ETH Tx source address insertion");
            }
            if control & 1 << 18 != 0 {
                return Err("ETH Tx segmentation");
            }
            if control & FD != 0 {
                self.tx.control = control;
                self.tx.data.clear();
            } else if self.tx.control == 0 {
                return Err("ETH Tx missing first descriptor");
            }
            for (addr, n) in [(a, lengths & 0x3fff), (b, lengths >> 16 & 0x3fff)] {
                if n == 0 {
                    continue;
                }
                let start = self.tx.data.len();
                if start + n as usize > 0x7fff {
                    return Err("ETH Tx frame too large");
                }
                self.tx.data.resize(start + n as usize, 0);
                self.r[DMACCATXBR] = addr;
                if m.read(addr, &mut self.tx.data[start..]).is_err() {
                    self.fault(Tx, 5);
                    return Ok(());
                }
            }
            let addr = self.r[DMACCATXDR];
            let ioc = lengths & TX_IOC != 0;
            self.advance(Tx);
            if control & LD == 0 {
                if !self.close_tx(m, addr, control & FD, ioc) {
                    return Ok(());
                }
                continue;
            }
            let tx = &mut self.tx;
            tx.descriptor = Some(addr);
            tx.ioc = ioc;
            tx.status = control & (FD | LD);
            tx.prepare()?;
            self.signal(1 << 10);
        }
        if self.tx.descriptor.is_some()
            && !self.tx.busy()
            && self.r[MACCR] & 2 != 0
            && self.clocks.tx
        {
            self.tx.check_jabber(self.r[MACCR])?;
            self.tx.connected = m.tx_connected();
            self.tx.start = now;
            self.tx.speed = self.speed();
            self.tx.end = Some(self.wire_end(now, self.tx.data.len(), self.tx.speed));
        }
        Ok(())
    }

    pub(super) fn fifo_size(&self) -> usize {
        self.fifo.iter().map(|p| p.data.len() - p.used).sum()
    }

    fn missed(&mut self, shift: u32) {
        let old = self.r[MTLRXQMPOCR] >> shift;
        let count = (old & 2047) + 1;
        self.r[MTLRXQMPOCR] = (self.r[MTLRXQMPOCR] & !(2047 << shift)) | (count << shift);
        if shift != 0 {
            let v = self.r[DMACMFCR];
            self.r[DMACMFCR] = if v & 2047 == 2047 { 0x8000 } else { v + 1 };
        }
    }

    pub(super) fn flush_rx(&mut self) {
        if self.r[DMACRXCR] & 0x80000001 == 0x80000000 {
            while self.fifo.pop_front().is_some() {
                self.missed(16);
            }
        }
    }

    pub(super) fn receive(&mut self, now: Tick, data: Vec<u8>, fcs: u32, m: &mut impl Memory) {
        let Some(packet) = self.accept(data, fcs) else {
            return;
        };
        if self.fifo_size() + packet.data.len() > 2048 {
            self.missed(0);
            self.r[MTLQICSR] |= 1 << 16;
        } else {
            self.fifo.push_back(packet);
        }
        self.flush_rx();
        self.drain(now, m);
    }

    fn write_status(&mut self, m: &mut impl Memory, addr: u32, words: [u32; 4]) -> bool {
        // Ownership is the commit point for both the payload and all other status words.
        for (i, v) in words.into_iter().enumerate() {
            if m.write(addr.wrapping_add(i as u32 * 4), &v.to_le_bytes())
                .is_err()
            {
                self.fault(Rx, 6);
                return false;
            }
        }
        self.advance(Rx);
        true
    }

    pub(super) fn drain(&mut self, now: Tick, m: &mut impl Memory) {
        let size = ((self.r[DMACRXCR] >> 1) & 0x3fff) as usize;
        let alt = (self.r[DMACRXRLR] >> 16) as usize;
        // RM0433 §58.4.1 p.2788. Acquisition precedes waiting for a packet.
        while self.r[DMACRXCR] & 1 != 0 {
            let Some([a, _, b, c]) = self.descriptor(Rx, m) else {
                return;
            };
            let Some(p) = self.fifo.front() else { return };
            let addr = self.r[DMACCARXDR];
            if a == u32::MAX || b == u32::MAX {
                self.signal(1 << 13);
                if !self.write_status(m, addr, [0, 0, 0, 0x60000000]) {
                    return;
                }
                continue;
            }
            let start = p.used;
            let mut used = start;

            for (ptr, valid, n) in [
                (a, 1 << 24, if alt != 0 { alt } else { size }),
                (b, 1 << 25, size),
            ] {
                if valid & c == 0 || used == p.data.len() || n == 0 {
                    continue;
                }
                // RM0433 §58.10 Tables 579/581 p.2907. Only the first buffer may be unaligned.
                let ptr = if used == 0 { ptr } else { ptr & !3 };
                self.r[DMACCARXBR] = ptr;
                let end = p.data.len().min(used + n);
                if m.write(ptr, &p.data[used..end]).is_err() {
                    self.fault(Rx, 4);
                    return;
                }
                used = end;
            }
            let last = used == p.data.len();
            let [vlan, ip, filter, flags] = if last { p.status } else { [0; 4] };
            let first = start == 0 && used != 0;
            let status =
                flags | used as u32 | if first { FD } else { 0 } | if last { LD } else { 0 };

            if !self.write_status(m, addr, [vlan, ip, filter, status]) {
                return;
            }
            let p = self.fifo.front_mut().unwrap();
            p.used = used;
            p.ioc |= used > start && c & RX_IOC != 0;
            if first {
                self.signal(ERI);
            }
            if last {
                let p = self.fifo.pop_front().unwrap();
                self.received(now, p.ioc);
            }
        }
    }
}
