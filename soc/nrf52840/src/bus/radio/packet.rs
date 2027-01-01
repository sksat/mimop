use super::{Bus, Packet, Radio, V7mBus, coded};

fn low(bits: u32) -> u8 {
    ((1u16 << bits) - 1) as u8
}

impl Radio {
    pub(super) fn bit(&self) -> u64 {
        if self.mode == 5 {
            512
        } else if self.mode == 6 {
            128
        } else if self.mode == 15 {
            256
        } else if matches!(self.mode, 1 | 4) {
            32
        } else {
            64
        }
    }
    pub(super) fn frequency(&self) -> u16 {
        (if self.reg[2] & 256 == 0 { 2400 } else { 2360 }) + (self.reg[2] & 127) as u16
    }
    fn preamble(&self) -> usize {
        if self.mode == 4 { 2 } else { 1 }
    }
    pub(super) fn prefix(&self, index: usize) -> Vec<u8> {
        if self.mode == 15 {
            return vec![0, 0, 0, 0, self.sfd as u8];
        }
        let n = (self.reg[6] >> 16 & 7) as usize;
        let base = self.reg[7 + usize::from(index != 0)].to_le_bytes();
        let mut address = base[4 - n..].to_vec();
        address.push(self.reg[9 + index / 4].to_le_bytes()[index % 4]);
        if matches!(self.mode, 5 | 6) {
            let mut bytes = vec![0x3c; 10];
            bytes.extend(address);
            return bytes;
        }
        let mut bytes = vec![if address[0] & 1 == 0 { 0xaa } else { 0x55 }; self.preamble()];
        bytes.extend(address);
        bytes
    }
    pub(super) fn config(&self) -> Option<()> {
        let c = self.reg[5];
        if matches!(self.mode, 5 | 6) {
            return (c & !0x100000 == 0x63800108
                && self.reg[13] == 0x103
                && self.reg[6] >> 16 & 7 == 3)
                .then_some(());
        }
        if self.mode == 15 {
            return (c == 0x6000008 && self.reg[6] <= 127 && self.reg[13] == 0x202).then_some(());
        }
        let l = c & 15;
        let s = c >> 16 & 15;
        if (self.devices[16] & 255 != 0 && (self.reg[6] & (1 << 24) != 0 || c & 256 == 0))
            || l > 8
            || s > 8
            || !(l + s).is_multiple_of(8)
            || c & !0x011f010f != 0
            || c >> 24 != u32::from(self.mode == 4)
            || !(2..=4).contains(&(self.reg[6] >> 16 & 7))
            || self.reg[13] & !0x103 != 0
        {
            return None;
        }
        Some(())
    }
    fn header(&self) -> usize {
        (self.reg[5] >> 8 & 1) as usize
            + ((self.reg[5] & 15) + (self.reg[5] >> 16 & 15)) as usize / 8
    }
    fn payload(&self, length: u8) -> Option<usize> {
        let n = u32::from(length);
        if self.mode == 15 {
            // Bit 7 of the PHR is reserved.
            return Some(((n & 127).checked_sub(2)?).min(self.reg[6]) as usize);
        }
        Some((n + (self.reg[6] >> 8 & 255)).min(self.reg[6] & 255) as usize)
    }
    // LENGTH and S1 follow each other bit by bit, each in the order that ENDIAN selects.
    fn join(&self, length: u8, s1: u8) -> Vec<u8> {
        let (l, s) = self.widths();
        let length = length & low(l);
        let s1 = s1 & low(s);
        match (l + s, self.reg[6] >> 24 & 1) {
            (0, _) => vec![],
            (16, _) => vec![length, s1],
            (_, 0) if l < 8 => vec![length | s1 << l],
            (_, 1) if s < 8 => vec![length << s | s1],
            _ => vec![length | s1],
        }
    }
    fn split(&self, air: &[u8]) -> (u8, u8) {
        let (l, s) = self.widths();
        match (l + s, self.reg[6] >> 24 & 1) {
            (0, _) => (0, 0),
            (16, _) => (air[0], air[1]),
            (_, _) if l == 0 => (0, air[0]),
            (_, _) if s == 0 => (air[0], 0),
            (_, 0) => (air[0] & low(l), air[0] >> l),
            _ => (air[0] >> s, air[0] & low(s)),
        }
    }
    fn widths(&self) -> (u32, u32) {
        (self.reg[5] & 15, self.reg[5] >> 16 & 15)
    }
    fn crc(&self, bytes: &[u8], prefix: usize) -> Vec<u8> {
        let n = (self.reg[13] & 3) as usize;
        if n == 0 {
            return vec![];
        }
        let start = if self.mode == 15 {
            prefix + 1
        } else if self.reg[13] & 256 != 0 {
            prefix
        } else {
            self.preamble()
        };
        let mut crc = self.reg[15];
        for &b in &bytes[start..] {
            for i in 0..8 {
                let feedback = (crc >> (8 * n - 1) ^ u32::from(b >> i)) & 1;
                crc <<= 1;
                if feedback != 0 {
                    crc ^= self.reg[14] | 1
                }
            }
        }
        crc.reverse_bits().to_be_bytes()[..n].to_vec()
    }
    fn whiten(&self, data: &mut [u8]) {
        if self.reg[6] & (1 << 25) == 0 {
            return;
        }
        let mut lfsr = self.reg[21] as u8 | 64;
        for b in data {
            for i in 0..8 {
                if lfsr & 1 != 0 {
                    *b ^= 1 << i;
                    lfsr ^= 0x88
                }
                lfsr >>= 1;
            }
        }
    }
    fn endian(&self, data: &mut [u8]) {
        if self.reg[6] & (1 << 24) != 0 {
            for b in data {
                *b = b.reverse_bits()
            }
        }
    }
    fn packing(&self) -> (usize, u32, bool) {
        let c = self.reg[5];
        ((c >> 8 & 1) as usize, c & 15, c & 0x1f0000 != 0)
    }
    pub(super) fn transmit(&self, now: u64, ram: &[u8]) -> Option<Packet> {
        let mut bytes = self.prefix(self.reg[11] as usize);
        let prefix = bytes.len();
        let (s0, l, s1) = self.packing();
        let head = s0 + usize::from(l != 0) + usize::from(s1);
        let data = ram.get(..head)?;
        let length = if l == 0 { 0 } else { data[s0] & low(l) };
        let n = self.payload(length)?;
        bytes.extend(&data[..s0]);
        bytes.extend(self.join(length, if s1 { data[head - 1] } else { 0 }));
        bytes.extend(ram.get(head..head + n)?);
        self.endian(&mut bytes[prefix..]);
        bytes.extend(self.crc(&bytes, prefix));
        self.whiten(&mut bytes[prefix..]);
        let duration = if matches!(self.mode, 5 | 6) {
            let s = coded::spread(self.mode);
            let bits = (bytes.len() - prefix) * 8;
            let mut air = coded::prefix(&bytes[10..prefix], self.mode);
            air.extend(coded::encode(&bytes[prefix..], bits, s));
            bytes = air;
            64 * (376 + (bits + 3) * s) as u64
        } else {
            bytes.len() as u64 * 8 * self.bit()
        };
        Some(Packet {
            frequency: self.frequency(),
            mode: self.mode,
            start: now,
            duration,
            bytes,
            level: self.reg[3] as i8,
        })
    }
    pub(super) fn receive(
        &mut self,
        ram: &mut [u8],
        prefix: usize,
        checkpoint: Option<u64>,
    ) -> Option<()> {
        let p = self.input.packets.get(self.selected)?;
        let mut bytes = if matches!(self.mode, 5 | 6) {
            let mut raw = self.prefix(self.matched as usize);
            raw.extend(coded::decode(p.bytes.get(47..)?, coded::spread(self.mode))?);
            raw
        } else {
            p.bytes.clone()
        };
        self.whiten(bytes.get_mut(prefix..)?);
        let end = bytes.len().checked_sub((self.reg[13] & 3) as usize)?;
        if end < prefix + self.header() {
            // Too short for its own header: nothing reaches RAM, and the CRC cannot match.
            self.ok &= checkpoint.is_some();
            return Some(());
        }
        if checkpoint.is_none() {
            self.ok = !self.input.collision(self.selected)
                && self.crc(&bytes[..end], prefix) == bytes[end..];
            self.rxcrc = bytes[end..]
                .iter()
                .fold(0, |x, b| x << 8 | u32::from(b.reverse_bits()));
        }
        let data = &mut bytes[prefix..end];
        self.endian(data);
        let (s0, l, s1) = self.packing();
        let (length, s1_value) = self.split(&data[s0..]);
        let n = match self.payload(length) {
            Some(n) => n.min(data.len() - self.header()),
            // The length leaves no room for the CRC.
            None => {
                self.ok &= checkpoint.is_some();
                0
            }
        };
        let mut out = data[..s0].to_vec();
        if l != 0 {
            out.push(length)
        }
        if s1 {
            out.push(s1_value)
        }
        let payload = &data[self.header()..self.header() + n];
        // AAR can be triggered by BCMATCH before the packet completes.
        if let Some(now) = checkpoint {
            let lead = if matches!(self.mode, 5 | 6) {
                376 * 64
            } else {
                prefix as u64 * 8 * self.bit()
            };
            let available = (now - p.start).saturating_sub(lead) / (8 * self.bit());
            if let Some(count) = (available as usize).checked_sub(self.header()) {
                out.extend(&payload[..count.min(n)]);
                let i = Bus::sram_offset(self.ptr, out.len() as u32)?;
                let fresh = out.get(self.transferred..)?;
                ram[i + self.transferred..i + out.len()].copy_from_slice(fresh);
                self.transferred = out.len();
            }
            return Some(());
        }
        let enabled = self.devices[16];
        if enabled & 255 != 0 && n >= 6 {
            let found = (0..8).find(|&i| {
                enabled & (1 << i) != 0
                    && (enabled >> (8 + i)) & 1 == u32::from(data[0] >> 6 & 1)
                    && payload[..4] == self.devices[i].to_le_bytes()
                    && payload[4..6] == self.devices[8 + i].to_le_bytes()[..2]
            });
            if let Some(i) = found {
                self.dai = i as u32;
                self.signal.raise(32)
            } else {
                self.signal.raise(64)
            }
        }
        out.extend(payload);
        if self.mode == 15 {
            out.push((i16::from(p.level) + 92).clamp(0, 255) as u8)
        }
        let i = Bus::sram_offset(self.ptr, out.len() as u32)?;
        let fresh = out.get(self.transferred..)?;
        ram[i + self.transferred..i + out.len()].copy_from_slice(fresh);
        self.transferred = out.len();
        Some(())
    }
}
