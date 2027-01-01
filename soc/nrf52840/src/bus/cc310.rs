mod chacha;
mod hash;
mod pka;
use super::{Bus, V7mBus, ecb, power::Power, register};
use serde::{Deserialize, Serialize};

#[derive(Default, Serialize, Deserialize)]
pub(super) struct Host {
    enabled: u32,
    rng: Entropy,
    dma: Dma,
    pka: pka::Pka,
    unmasked: u32,
    pending: u32,
    key: u32,
    locked: bool,
    lifecycle: Option<u32>,
    written: u8,
}
impl Host {
    pub fn valid(&self) -> bool {
        self.enabled <= 1
            && self.key <= 2
            && matches!(self.lifecycle, None | Some(0 | 2))
            && self.written <= 15
    }
    pub fn access(&mut self, o: u32, w: Option<u32>, ram: &mut [u8], power: &Power) -> Option<u32> {
        match (o, w) {
            (0x500, _) => register(&mut self.enabled, w, 1),
            _ if self.enabled == 0 => None,
            (0x181c, _) => register(&mut self.pka.clock, w, 1),
            (0x1000..=0x10ff, _) => {
                let v = self.pka.access(o - 0x1000, w)?;
                if o == 0x1080 && w.is_some_and(|v| v >> 27 == 0) {
                    self.pending |= 1 << 9;
                }
                Some(v)
            }
            (0x1c2c | 0x1c34, Some(n)) => {
                if o == 0x1c34 || self.dma.to_local {
                    self.dma.local_transfer(o == 0x1c34, n, ram, power)?;
                } else {
                    self.dma.transfer(n, ram, power)?;
                }
                self.pending |= if matches!(self.dma.engine, 2 | 7) || self.dma.mac() {
                    64
                } else {
                    192
                };
                Some(0)
            }
            (0x1380..=0x19ff | 0x1c00..=0x1dff, _) => self.dma.register(o - 0x1000, w),
            (0x1a00, None) => Some(self.pending),
            (0x1a04, _) => {
                if let Some(v) = w {
                    self.unmasked = !v & 0x1ffffff;
                }
                Some(!self.unmasked & 0x1ffffff)
            }
            (0x1a08, Some(v)) => {
                self.pending &= !v;
                Some(0)
            }
            (0x1100..=0x11ff, _) => self.rng.access(o, w),
            (0x1a38, _) => register(&mut self.key, w, 2),
            (0x1a4c, None | Some(0 | 1)) => {
                self.locked |= w == Some(1);
                Some(self.locked.into())
            }
            (0x1a50, None) => Some((self.written == 15).into()),
            // Only validity is observable. Keep key material out of snapshots.
            (0x1a50..=0x1a5c, Some(_)) if self.lifecycle.is_some() => {
                self.written |= 1 << ((o - 0x1a50) / 4);
                Some(0)
            }
            (0x1a60, Some(v @ (0 | 2))) => {
                self.lifecycle.get_or_insert(v);
                Some(0)
            }
            (0x1a60, None) => Some(self.lifecycle.map_or(2, |v| v | 256)),
            _ => None,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Entropy {
    clock: u32,
    source: u32,
    oscillator: u32,
    period: u32,
    mask: u32,
    status: u32,
    data: Option<[u32; 6]>,
}
impl Default for Entropy {
    fn default() -> Self {
        Self {
            clock: 0,
            source: 0,
            oscillator: 0,
            period: 65535,
            mask: 63,
            status: 0,
            data: None,
        }
    }
}
impl Entropy {
    fn access(&mut self, o: u32, w: Option<u32>) -> Option<u32> {
        match (o, w) {
            (0x1100, _) => register(&mut self.mask, w, 63),
            (0x1104, None) => Some(self.status),
            (0x1108, Some(v)) => {
                self.status &= !v;
                Some(0)
            }
            (0x110c, _) => register(&mut self.oscillator, w, 3),
            (0x1110, None) => Some(self.data.is_some().into()),
            (0x1114..=0x1128, None) => Some(self.data?[(o as usize - 0x1114) / 4]),
            (0x112c, _) => register(&mut self.source, w, 1),
            (0x1130, _) => register(&mut self.period, w, !0),
            (0x1140, Some(1)) => {
                *self = Self::default();
                Some(0)
            }
            (0x11b8, None) => Some(self.clock & self.source),
            (0x11c4, Some(_)) => register(&mut self.clock, w, 1),
            _ => None,
        }
    }
}
impl Host {
    pub fn irq(&self) -> bool {
        self.enabled != 0 && self.pending & self.unmasked != 0
    }
}
impl super::Bus {
    /// Active oscillator and sample interval in CPU clocks for the external noise source.
    pub fn cc310_sampling(&self) -> Option<(u32, u32)> {
        let r = &self.cc310.rng;
        (self.cc310.enabled & r.clock & r.source != 0).then_some((r.oscillator, r.period))
    }
    /// Inject a completed 192-bit entropy collection, low word first.
    pub fn supply_cc310_entropy(&mut self, words: [u32; 6]) -> bool {
        if self.cc310_sampling().is_none() {
            return false;
        }
        let h = &mut self.cc310;
        h.rng.data = Some(words);
        h.rng.status |= 1;
        if h.rng.mask & 1 == 0 {
            h.pending |= 1 << 10
        }
        true
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Dma {
    local: std::collections::BTreeMap<u32, u8>,
    local_src: u32,
    local_dst: u32,
    to_local: bool,
    din_endian: u32,
    dout_endian: u32,
    cpu_size: usize,
    input: Vec<u8>,
    output: std::collections::VecDeque<u8>,
    write_last: bool,
    read_last: bool,
    chacha: chacha::ChaCha,
    hash: hash::Hash,
    aes_clk: u32,
    dma_clk: u32,
    engine: u32,
    src: u32,
    dst: u32,
    size: u32,
    mode: u32,
    key: u128,
    written: u8,
    iv: u128,
    ctr: u128,
    hold: u32,
    remaining: u32,
    subkey: Option<u128>,
}
impl Dma {
    fn register(&mut self, o: u32, w: Option<u32>) -> Option<u32> {
        match o {
            0xc48 if self.cpu_size == 0 && self.output.is_empty() && (1..=65535).contains(&w?) => {
                self.cpu_size = w? as usize;
                Some(0)
            }
            0xc50 if w.is_none() => Some(1),
            0xd50 if w.is_none() => Some(u32::from(self.output.is_empty())),
            0xc44 | 0xc58 if w.is_some() => {
                self.input.clear();
                self.cpu_size = 0;
                self.write_last = false;
                Some(0)
            }
            0xd58 if w.is_some() => {
                self.output.clear();
                self.read_last = false;
                Some(0)
            }
            0xc4c if w == Some(1) => {
                self.write_last = true;
                Some(0)
            }
            0xd44 if w == Some(1) => {
                self.read_last = true;
                Some(0)
            }
            0xc00 if self.dma_clk == 1 => self.cpu_word(w),
            0x858 => register(&mut self.chacha.clock, w, 1),
            0x380..=0x3e8 => self.chacha.access(o, w),
            0x818 => register(&mut self.hash.clock, w, 1),
            0x640..=0x7e8 => self.hash.access(o, w),
            0x810 => register(&mut self.aes_clk, w, 1),
            0x820 => register(&mut self.dma_clk, w, 1),
            0x900 if w.is_none_or(|v| matches!(v, 0..=3 | 7 | 9 | 10 | 16)) => {
                register(&mut self.engine, w, 16)
            }
            0x910 | 0x91c | 0xc20 | 0xd20 if w.is_none() => Some(0),
            0xc28 => {
                self.src = w?;
                Some(0)
            }
            0xd28 => {
                self.dst = w?;
                Some(0)
            }
            0xc30 => register(&mut self.local_src, w, !0),
            0xd30 => register(&mut self.local_dst, w, !0),
            0xc38 | 0xd38 if w.is_none() => Some(0),
            0xc3c => register(&mut self.din_endian, w, 1),
            0xd3c => register(&mut self.dout_endian, w, 1),
            0xd2c | 0xd34 => {
                self.to_local = o == 0xd34;
                self.size = w?;
                Some(0)
            }
            _ if self.aes_clk == 0 => None,
            0x470 if w.is_none() => Some(0),
            0x4c0 if w.is_none_or(|v| matches!(v, 0 | 1 | 4 | 5 | 8 | 9 | 12 | 28)) => {
                register(&mut self.mode, w, 28)
            }
            0x4bc => register(&mut self.remaining, w, !0),
            0x4d8 => register(&mut self.hold, w, 1),
            0x4f4 if w == Some(1) => {
                self.key = 0;
                self.written = 0;
                self.iv = 0;
                self.ctr = 0;
                self.mode = 0;
                self.remaining = 0;
                self.hold = 0;
                self.subkey = None;
                Some(0)
            }
            0x47c if w == Some(1) && self.written == 15 => {
                self.subkey = Some(Self::double(self.encrypt(0)));
                self.iv = 0;
                Some(0)
            }
            0x524 if w == Some(1) && self.mode == 28 => {
                self.authenticate(&[])?;
                Some(0)
            }
            0x460..=0x46c => {
                let shift = (o & 15) * 8;
                if let Some(v) = w {
                    self.ctr =
                        (self.ctr & !(u128::from(!0u32) << shift)) | (u128::from(v) << shift);
                }
                Some((self.ctr >> shift) as u32)
            }
            0x400..=0x40c | 0x440..=0x44c => {
                let i = (o & 15) / 4;
                let word = if o < 0x440 {
                    w?;
                    self.written |= 1 << i;
                    &mut self.key
                } else {
                    &mut self.iv
                };
                let shift = i * 32;
                if let Some(v) = w {
                    *word = (*word & !(u128::from(u32::MAX) << shift)) | u128::from(v) << shift;
                }
                Some((*word >> shift) as u32)
            }
            _ => None,
        }
    }

    fn encrypt(&self, v: u128) -> u128 {
        u128::from_be_bytes(ecb::encrypt(self.key.to_be_bytes(), v.to_be_bytes()))
    }
    fn double(x: u128) -> u128 {
        x << 1 ^ if x >> 127 != 0 { 0x87 } else { 0 }
    }
    fn mac(&self) -> bool {
        self.engine == 1 && matches!(self.mode, 12 | 28)
    }
    fn authenticate(&mut self, data: &[u8]) -> Option<()> {
        let mut rest = data;
        while rest.len() > 16 {
            self.iv = self.encrypt(self.iv ^ u128::from_be_bytes(rest[..16].try_into().ok()?));
            rest = &rest[16..];
        }
        let mut last = [0; 16];
        last[..rest.len()].copy_from_slice(rest);
        let k = if self.mode == 28 && self.remaining == 0 {
            let k = self.subkey?;
            if rest.len() == 16 {
                k
            } else {
                last[rest.len()] = 128;
                Self::double(k)
            }
        } else {
            if rest.len() != 16 {
                return None;
            }
            0
        };
        self.iv = self.encrypt(self.iv ^ k ^ u128::from_be_bytes(last));
        Some(())
    }
    fn chained(&mut self, mut data: Vec<u8>) -> Option<Vec<u8>> {
        if matches!(self.mode, 12 | 28) {
            return None;
        }
        if self.engine == 3 {
            self.hash.update(&data, false)?;
        }
        let n = data.len();
        self.process(&mut data, 0, 0, n)?;
        if self.engine == 3 {
            return Some(data);
        }
        self.hash.update(&data, false)?;
        Some(if self.engine == 10 {
            self.hash.digest()
        } else {
            vec![]
        })
    }
    fn cpu_word(&mut self, w: Option<u32>) -> Option<u32> {
        if let Some(word) = w {
            let remaining = self.cpu_size.checked_sub(self.input.len())?;
            if remaining == 0
                || remaining < 4 && !self.write_last
                || remaining > 4 && self.write_last
            {
                return None;
            }
            self.input
                .extend_from_slice(&word.to_le_bytes()[..remaining.min(4)]);
            if self.input.len() == self.cpu_size {
                self.write_last = false;
                self.cpu_size = 0;
                let mut data = std::mem::take(&mut self.input);
                if matches!(self.engine, 2 | 3 | 10) {
                    self.output = self.chained(data)?.into();
                    return Some(0);
                }
                let len = data.len();
                self.process(&mut data, 0, 0, len)?;
                if !self.mac() && self.engine != 7 {
                    self.output = data.into();
                }
            }
            Some(0)
        } else {
            let len = self.output.len();
            if len == 0 || len < 4 && !self.read_last || len > 4 && self.read_last {
                return None;
            }
            let mut word = [0; 4];
            for byte in &mut word[..len.min(4)] {
                *byte = self.output.pop_front()?;
            }
            self.read_last = false;
            Some(u32::from_le_bytes(word))
        }
    }
    fn local_transfer(
        &mut self,
        from_local: bool,
        n: u32,
        ram: &mut [u8],
        power: &Power,
    ) -> Option<()> {
        if self.dma_clk != 1 || n == 0 || n as usize > ram.len() {
            return None;
        }
        let len = n as usize;
        let mut data = if from_local {
            let end = self.local_src.checked_add(n)?;
            let mut data = self
                .local
                .range(self.local_src..end)
                .map(|(_, v)| *v)
                .collect::<Vec<_>>();
            if data.len() != len {
                return None;
            }
            if self.din_endian != 0 {
                for word in data.chunks_mut(4) {
                    word.reverse();
                }
            }
            data
        } else {
            let a = Bus::sram_offset(self.src, n)?;
            if !power.accessible(a, len) {
                return None;
            }
            ram.get(a..a + len)?.to_vec()
        };
        if matches!(self.engine, 2 | 3 | 10) {
            data = self.chained(data)?;
        } else {
            self.process(&mut data, 0, 0, len)?;
            if self.mac() || self.engine == 7 {
                data.clear();
            }
        }
        if !data.is_empty() {
            if data.len() != self.size as usize {
                return None;
            }
            if self.to_local {
                if self.dout_endian != 0 {
                    for word in data.chunks_mut(4) {
                        word.reverse();
                    }
                }
                let end = self.local_dst.checked_add(self.size)?;
                self.local.extend((self.local_dst..end).zip(data));
            } else {
                let b = Bus::sram_offset(self.dst, self.size)?;
                if !power.accessible(b, data.len()) {
                    return None;
                }
                ram.get_mut(b..b + data.len())?.copy_from_slice(&data);
            }
        }
        self.size = 0;
        self.to_local = false;
        Some(())
    }
    fn transfer(&mut self, n: u32, ram: &mut [u8], power: &Power) -> Option<()> {
        if self.dma_clk != 1 || n == 0 {
            return None;
        }
        let a = Bus::sram_offset(self.src, n)?;
        let len = n as usize;
        if !power.accessible(a, len) {
            return None;
        }
        if matches!(self.engine, 2 | 3 | 10) {
            let data = self.chained(ram.get(a..a + len)?.to_vec())?;
            if !data.is_empty() {
                let b = Bus::sram_offset(self.dst, self.size)?;
                if self.size as usize != data.len() || !power.accessible(b, data.len()) {
                    return None;
                }
                ram.get_mut(b..b + data.len())?.copy_from_slice(&data);
            }
            self.size = 0;
            return Some(());
        }
        let b = if self.mac() || self.engine == 7 {
            a
        } else {
            let b = Bus::sram_offset(self.dst, n)?;
            if n != self.size || !power.accessible(b, len) || (a != b && a.abs_diff(b) < len) {
                return None;
            }
            b
        };
        self.process(ram, a, b, len)?;
        self.size = 0;
        Some(())
    }
    fn process(&mut self, ram: &mut [u8], a: usize, b: usize, len: usize) -> Option<()> {
        match self.engine {
            7 => return self.hash.update(&ram[a..a + len], false),
            16 if self.chacha.clock == 1 => {
                ram.copy_within(a..a + len, b);
                self.chacha.apply(&mut ram[b..b + len]);
            }
            0 => ram.copy_within(a..a + len, b),
            1..=3 | 9 | 10 if self.aes_clk == 1 && self.written == 15 => {
                if self.remaining != 0 {
                    self.remaining = self.remaining.checked_sub(len as u32)?;
                }
                if matches!(self.mode, 12 | 28) {
                    self.authenticate(&ram[a..a + len])?;
                    if self.engine == 9 {
                        ram.copy_within(a..a + len, b);
                    }
                } else if self.engine != 9 {
                    if self.mode < 8 && !len.is_multiple_of(16) {
                        return None;
                    }
                    for i in (0..len).step_by(16) {
                        let m = (len - i).min(16);
                        let mut block = [0; 16];
                        block[..m].copy_from_slice(&ram[a + i..a + i + m]);
                        let input = u128::from_be_bytes(block);
                        let chain = if self.mode & 4 != 0 { self.iv } else { 0 };
                        let output = if self.mode & 8 != 0 {
                            let stream = self.encrypt(self.ctr);
                            if self.hold == 0 {
                                self.ctr = self.ctr.wrapping_add(1);
                            }
                            input ^ stream
                        } else if self.mode & 1 != 0 {
                            u128::from_be_bytes(ecb::decrypt(self.key.to_be_bytes(), block)) ^ chain
                        } else {
                            self.encrypt(input ^ chain)
                        };
                        if self.mode & 4 != 0 {
                            self.iv = if self.mode & 1 == 0 { output } else { input };
                        }
                        ram[b + i..b + i + m].copy_from_slice(&output.to_be_bytes()[..m]);
                    }
                } else {
                    return None;
                }
            }
            _ => return None,
        }
        Some(())
    }
}
