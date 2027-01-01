use super::{Bus, Packet, Radio, V7mBus, coded};
use crate::bus::Dma;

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
            + ((self.reg[5] & 15) + (self.reg[5] >> 16 & 15)).div_ceil(8) as usize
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
    pub(super) fn padding(&self) -> u64 {
        let (l, s) = self.widths();
        u64::from((l + s).next_multiple_of(8) - l - s)
    }
    fn field(&self, value: u8, bits: u32) -> u8 {
        if bits == 0 || self.reg[6] & (1 << 24) == 0 {
            value & low(bits)
        } else {
            value.reverse_bits() >> (8 - bits)
        }
    }
    fn join(&self, length: u8, s1: u8) -> Vec<u8> {
        let (l, s) = self.widths();
        let word = u16::from(self.field(length, l)) | u16::from(self.field(s1, s)) << l;
        word.to_le_bytes()[..(l + s).div_ceil(8) as usize].to_vec()
    }
    fn split(&self, air: &[u8]) -> (u8, u8) {
        let (l, s) = self.widths();
        let word = u16::from_le_bytes([
            air.first().copied().unwrap_or(0),
            air.get(1).copied().unwrap_or(0),
        ]);
        (self.field(word as u8, l), self.field((word >> l) as u8, s))
    }
    // Keep the payload byte-aligned internally. Only the air representation is packed.
    fn pack_air(&self, data: &mut [u8]) {
        let pad = self.padding();
        if pad == 0 {
            return;
        }
        let h = self.header();
        for i in h..data.len() {
            data[i - 1] |= data[i] << (8 - pad);
            data[i] >>= pad;
        }
    }
    fn unpack_air(&self, data: &mut [u8]) {
        let pad = self.padding();
        if pad == 0 {
            return;
        }
        let h = self.header();
        for i in (h..data.len()).rev() {
            data[i] = data[i] << pad | data[i - 1] >> (8 - pad);
        }
        data[h - 1] &= 255 >> pad;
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
        for (index, &b) in bytes.iter().enumerate().skip(start) {
            let pad = if index + 1 == prefix + self.header() {
                self.padding()
            } else {
                0
            };
            for i in 0..8 - pad {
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
    pub(super) fn begin_dma(&mut self, now: u64, ram: &Dma<'_>, i: usize) -> Option<()> {
        let (s0, l, s1) = self.packing();
        let head = s0 + usize::from(l != 0) + usize::from(s1);
        let length = if l == 0 {
            0
        } else {
            ram.get(i..i + head)?[s0] & low(l)
        };
        let n = self.payload(length)?;
        Bus::sram_offset(self.ptr, (head + n).max(1) as u32)?;
        let bytes = ram.get(i..i + head)?.to_vec();
        let prefix = self.prefix(self.reg[11] as usize).len();
        let coded = matches!(self.mode, 5 | 6);
        let lead = if coded {
            376 * 64
        } else {
            prefix as u64 * 8 * self.bit()
        };
        let payload = now + lead + (self.header() as u64 * 8 - self.padding()) * self.bit();
        let duration = payload - now
            + ((n as u64 + u64::from(self.reg[13] & 3)) * 8 + if coded { 3 } else { 0 })
                * self.bit();
        self.frame(now, duration, prefix);
        if n == 0 {
            self.output.packets.push(self.transmit(now, &bytes)?);
        } else {
            self.tx = Some(super::Tx {
                start: now,
                bytes,
                next: i + head,
                end: i + head + n,
                exported: false,
            });
            self.queue(payload, 31);
        }
        Some(())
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
        self.endian(&mut bytes[prefix..prefix + s0]);
        self.endian(&mut bytes[prefix + self.header()..]);
        bytes.extend(self.crc(&bytes, prefix));
        self.pack_air(&mut bytes[prefix..]);
        self.whiten(&mut bytes[prefix..]);
        *bytes.last_mut()? &= 255 >> self.padding();
        let duration = if matches!(self.mode, 5 | 6) {
            let s = coded::spread(self.mode);
            let bits = (bytes.len() - prefix) * 8;
            let mut air = coded::prefix(&bytes[10..prefix], self.mode);
            air.extend(coded::encode(&bytes[prefix..], bits, s));
            bytes = air;
            64 * (376 + (bits + 3) * s) as u64
        } else {
            (bytes.len() as u64 * 8 - self.padding()) * self.bit()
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
        ram: &mut Dma<'_>,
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
        self.unpack_air(&mut bytes[prefix..]);
        if checkpoint.is_none() {
            self.ok = !self.input.collision(self.selected)
                && self.crc(&bytes[..end], prefix) == bytes[end..];
            self.rxcrc = bytes[end..]
                .iter()
                .fold(0, |x, b| x << 8 | u32::from(b.reverse_bits()));
        }
        let data = &mut bytes[prefix..end];
        let (s0, l, s1) = self.packing();
        self.endian(&mut data[..s0]);
        self.endian(&mut data[self.header()..]);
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
        if self.mode == 15
            && self.transferred < 5
            && n >= 4
            && checkpoint.is_none_or(|now| now - p.start >= (prefix as u64 + 5) * 8 * self.bit())
            && let (Some((ones, little)), Some(mask)) = (self.mhr_format, self.mhr_mask)
        {
            let octets = payload[..4].try_into().ok()?;
            let mac = if little {
                u32::from_le_bytes(octets)
            } else {
                u32::from_be_bytes(octets)
            };
            if (mac ^ self.mhr_pattern) & (if ones { mask } else { !mask }) == 0 {
                self.signal.raise(1 << 23);
            }
        }
        // AAR can be triggered by BCMATCH before the packet completes.
        if let Some(now) = checkpoint {
            let lead = if matches!(self.mode, 5 | 6) {
                376 * 64
            } else {
                prefix as u64 * 8 * self.bit()
            };
            let available =
                ((now - p.start).saturating_sub(lead) / self.bit() + self.padding()) / 8;
            if let Some(count) = (available as usize).checked_sub(self.header()) {
                out.extend(&payload[..count.min(n)]);
                let i = Bus::sram_offset(self.ptr, out.len() as u32)?;
                let fresh = out.get(self.transferred..)?;
                ram.get_mut(i + self.transferred..i + out.len())?
                    .copy_from_slice(fresh);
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
        ram.get_mut(i + self.transferred..i + out.len())?
            .copy_from_slice(fresh);
        self.transferred = out.len();
        Some(())
    }
}
