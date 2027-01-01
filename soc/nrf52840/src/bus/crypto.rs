use super::V7mBus;
use super::{Bus, Signal, ecb::encrypt, register};
use crate::bus::Dma;
use serde::{Deserialize, Serialize};

#[derive(Default, Serialize, Deserialize)]
enum Job {
    #[default]
    Idle,
    Resolve(Option<u32>),
    Key(Option<u64>),
    Packet(u64, usize, Vec<u8>),
    Receive,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Accelerator {
    pub signal: Signal,
    enable: u32,
    mode: u32,
    config: u32,
    input: u32,
    output: u32,
    scratch: u32,
    max: u32,
    rate: u32,
    shorts: u32,
    status: u32,
    job: Job,
    key: [u8; 16],
    nonce: [u8; 13],
    ready: bool,
}

impl Default for Accelerator {
    fn default() -> Self {
        Self {
            signal: Signal::default(),
            enable: 0,
            mode: 1,
            config: 0,
            input: 0,
            output: 0,
            scratch: 0,
            max: 251,
            rate: 0,
            shorts: 0,
            status: 0,
            job: Job::Idle,
            key: [0; 16],
            nonce: [0; 13],
            ready: false,
        }
    }
}

impl Accelerator {
    pub fn valid(&self) -> bool {
        self.signal.valid(7)
            && matches!(self.enable, 0 | 2 | 3)
            && matches!(self.job, Job::Idle) == self.signal.due.is_none()
            && self.rate <= 3
            && match &self.job {
                Job::Packet(t, n, data) => {
                    matches!(t, 32 | 64 | 128 | 512)
                        && *n <= 251
                        && (data.is_empty() || (4..3 + n).contains(&data.len()))
                }
                _ => true,
            }
            && self.mode & !0x103001f == 0
            && (27..=251).contains(&self.max)
    }
    pub fn access(
        &mut self,
        now: u64,
        ram: &Dma<'_>,
        radio: &super::radio::Radio,
        o: u32,
        w: Option<u32>,
    ) -> Option<u32> {
        let aar = self.enable == 3;
        match (o, w) {
            (0 | 4 | 8 | 12, None | Some(0)) => {}
            (8, Some(1)) => {
                if aar && self.signal.due.is_some() {
                    self.signal.raise(1)
                }
                self.job = Job::Idle;
                self.signal.due = None;
                self.ready = false;
            }
            (0x400, None) => return Some(self.status),
            (4, Some(1))
                if self.enable == 2
                    && self.mode & 1 != 0
                    && radio.payload_due(self.input).is_some() =>
            {
                let due = radio.payload_due(self.input)?;
                match &mut self.job {
                    Job::Key(rx) if self.signal.due? < due => *rx = Some(due),
                    Job::Idle if self.ready => {
                        self.signal.due = Some(due);
                        self.job = Job::Receive;
                    }
                    _ => return None,
                }
            }
            (12, Some(1)) if self.enable == 2 => {
                // In RX the radio's PAYLOAD deadline already follows the coding indicator.
                if let Job::Packet(ticks, ..) = &mut self.job {
                    let new_ticks = [64, 32, 512, 128][self.rate as usize];
                    let remaining = self.signal.due?.checked_sub(now)?;
                    self.signal.due =
                        Some(now.checked_add(remaining.checked_mul(new_ticks)?.div_ceil(*ticks))?);
                    *ticks = new_ticks;
                }
            }
            (_, Some(_)) if self.signal.due.is_some() => return None,
            (0x500, Some(v @ (0 | 2 | 3))) => {
                self.enable = v;
                self.ready = false;
            }
            (0x500, None) => return Some(self.enable),
            (0x504, Some(v)) if aar && !(1..=16).contains(&v) => return None,
            (0x504, Some(v)) if !aar && v & !0x1030001 != 0 => return None,
            (0x504, _) => return register(&mut self.mode, w, !0),
            (0x508, _) => return register(&mut self.config, w, !0),
            (0x50c, _) if !aar => return register(&mut self.input, w, !0),
            (0x510, _) => return register(&mut self.output, w, !0),
            (0x514, _) => return register(&mut self.scratch, w, !0),
            (0x518, Some(v)) if !(27..=251).contains(&v) => return None,
            (0x518, _) if !aar => return register(&mut self.max, w, 251),
            (0x51c, _) if !aar => return register(&mut self.rate, w, 3),
            (0x200, _) if !aar => return register(&mut self.shorts, w, 1),
            (0, Some(1)) if aar && (1..=16).contains(&self.mode) => {
                let scratch = Bus::sram_offset(self.scratch, 3)?;
                ram.get(scratch..scratch + 3)?;
                let a = Bus::sram_offset(self.output, 9)? + 3;
                let mut block = [0; 16];
                block[13..].copy_from_slice(&[
                    ram.byte(a + 5)?,
                    ram.byte(a + 4)?,
                    ram.byte(a + 3)?,
                ]);
                let mut found = None;
                for i in 0..self.mode {
                    let k = Bus::sram_offset(self.config.checked_add(16 * i)?, 16)?;
                    let hash = encrypt(ram.get(k..k + 16)?.try_into().ok()?, block);
                    if ram.get(a..a + 3)? == [hash[15], hash[14], hash[13]] {
                        found = Some(i);
                        break;
                    }
                }
                self.job = Job::Resolve(found);
                self.signal.due =
                    Some(now + 64 * (1 + 6 * u64::from(found.map_or(self.mode, |i| i + 1))));
            }
            (0, Some(1)) if self.enable == 2 && self.mode & !0x1030001 == 0 => {
                let k = Bus::sram_offset(self.config, 33)?;
                self.check_scratch(ram)?;
                self.key.copy_from_slice(ram.get(k..k + 16)?);
                self.nonce[..5].copy_from_slice(ram.get(k + 16..k + 21)?);
                self.nonce[4] = (self.nonce[4] & 127) | (ram.byte(k + 24)? << 7);
                self.nonce[5..].copy_from_slice(ram.get(k + 25..k + 33)?);
                self.job = Job::Key(None);
                self.signal.due = Some(now + 50 * 64);
            }
            (4, Some(1)) if self.enable == 2 && self.ready => self.start(now, ram)?,
            _ => return None,
        }
        Some(0)
    }
    pub fn feeds_tx(&self, ptr: u32) -> bool {
        self.enable == 2 && self.mode & 1 == 0 && self.output == ptr
    }
    pub fn tx_packet(&self, ram: &Dma<'_>, ptr: u32) -> Option<Vec<u8>> {
        if !self.feeds_tx(ptr) {
            return None;
        }
        let (i, _, len) = self.length(ram)?;
        let mut data = ram.get(i..i + 3 + len)?.to_vec();
        if len != 0 {
            data[1] = (len + 4) as u8;
            let tag = self.transform(&mut data, false, ram)?;
            data.extend(tag)
        }
        Some(data)
    }
    pub fn encrypting(&self) -> bool {
        matches!(self.job, Job::Packet(..)) || matches!(self.job, Job::Key(_)) && self.shorts != 0
    }
    fn stream_size(&self) -> usize {
        16 + if self.mode >> 24 == 0 {
            27
        } else {
            self.max as usize
        }
    }
    fn generate(&self, stream: &mut [u8]) {
        let mut counter = [0; 16];
        counter[0] = 1;
        counter[1..14].copy_from_slice(&self.nonce);
        for (i, block) in stream.chunks_mut(16).enumerate() {
            counter[15] = i as u8;
            block.copy_from_slice(&encrypt(self.key, counter)[..block.len()]);
        }
    }
    fn check_scratch(&self, ram: &Dma<'_>) -> Option<usize> {
        let n = self.stream_size() as u32;
        let i = Bus::sram_offset(self.scratch, n)?;
        ram.get(i..i + n as usize)?;
        Some(i)
    }
    fn length(&self, ram: &Dma<'_>) -> Option<(usize, usize, usize)> {
        let i = Bus::sram_offset(self.input, 3)?;
        let extended = self.mode >> 24 != 0;
        let n = usize::from(ram.byte(i + 1)? & if extended { 255 } else { 31 });
        let len = n.saturating_sub(4 * (self.mode as usize & 1));
        if len > if extended { self.max as usize } else { 27 } {
            return None;
        }
        self.check_scratch(ram)?;
        Bus::sram_offset(self.input, 3 + n as u32)?;
        Some((i, n, len))
    }
    fn start(&mut self, now: u64, ram: &Dma<'_>) -> Option<()> {
        let (_, _, len) = self.length(ram)?;
        let bit_ticks = [64, 32, 512, 128][(self.mode as usize >> 16) & 3];
        self.signal.due = Some(now + (2 + u64::from(len != 0)) * 8 * bit_ticks);
        self.job = Job::Packet(bit_ticks, len, Vec::new());
        Some(())
    }
    pub fn finish(&mut self, now: u64, ram: &mut Dma<'_>) -> Option<()> {
        self.signal.due = None;
        match std::mem::take(&mut self.job) {
            Job::Idle => return None,
            Job::Resolve(result) => {
                if let Some(i) = result {
                    self.status = i;
                    self.signal.raise(3)
                } else {
                    self.signal.raise(5)
                }
            }
            Job::Key(rx) => {
                let start = self.check_scratch(ram)?;
                let len = self.stream_size();
                self.generate(ram.get_mut(start..start + len)?);
                self.ready = true;
                self.signal.raise(1);
                if let Some(due) = rx {
                    self.signal.due = Some(due);
                    self.job = Job::Receive;
                } else if self.shorts != 0 {
                    self.start(now, ram)?
                }
            }
            Job::Packet(ticks, len, mut plain) if len != 0 => {
                let decrypt = self.mode & 1 != 0;
                let input =
                    Bus::sram_offset(self.input, (3 + len + 4 * usize::from(decrypt)) as u32)?;
                let output =
                    Bus::sram_offset(self.output, (3 + len + 4 * usize::from(!decrypt)) as u32)?;
                let scratch = self.check_scratch(ram)?;
                if plain.is_empty() {
                    plain.extend_from_slice(ram.get(input..input + 3)?);
                    plain[1] = (len + 4 * usize::from(!decrypt)) as u8;
                    ram.get_mut(output..output + 3)?.copy_from_slice(&plain);
                }
                let index = plain.len();
                let byte = ram.byte(input + index)?;
                let result = byte ^ ram.byte(scratch + 16 + index - 3)?;
                ram.get_mut(output + index..output + index + 1)?[0] = result;
                plain.push(if decrypt { result } else { byte });
                if plain.len() < len + 3 {
                    self.signal.due = Some(now + ticks * 8);
                    self.job = Job::Packet(ticks, len, plain);
                } else {
                    let tag = self.tag(&plain, ram.get(scratch..scratch + 4)?);
                    if decrypt {
                        self.status = u32::from(ram.get(input + 3 + len..input + 7 + len)? == tag);
                    } else {
                        ram.get_mut(output + 3 + len..output + 7 + len)?
                            .copy_from_slice(&tag);
                    }
                    self.signal.raise(2);
                }
            }
            Job::Packet(..) | Job::Receive => {
                let data = if self.mode & 1 == 0 {
                    self.tx_packet(ram, self.output)?
                } else {
                    let (i, n, len) = self.length(ram)?;
                    let mut data = ram.get(i..i + 3 + len)?.to_vec();
                    data[1] = len as u8;
                    // Empty packets pass, and lengths 1-4 hold no payload before the MIC.
                    self.status = u32::from(n == 0);
                    if len != 0 {
                        let tag = self.transform(&mut data, true, ram)?;
                        self.status = u32::from(ram.get(i + 3 + len..i + 7 + len)? == tag)
                    }
                    data
                };
                let o = Bus::sram_offset(self.output, data.len() as u32)?;
                ram.get_mut(o..o + data.len())?.copy_from_slice(&data);
                self.signal.raise(2);
            }
        }
        Some(())
    }

    // Bluetooth LE authenticates the masked header and plaintext before masking the MIC with S0.
    fn transform(&self, data: &mut [u8], decrypt: bool, ram: &Dma<'_>) -> Option<[u8; 4]> {
        let start = self.check_scratch(ram)?;
        // Radio can request the predicted TX frame before ENDKSGEN.
        let mut pending = [0; 267];
        let stream = if matches!(self.job, Job::Key(_)) {
            self.generate(&mut pending[..self.stream_size()]);
            &pending[..self.stream_size()]
        } else {
            ram.get(start..start + self.stream_size())?
        };
        let (mask, payload) = stream.split_at(16);
        let tag = (!decrypt).then(|| self.tag(data, mask));
        for (b, stream) in data[3..].iter_mut().zip(payload) {
            *b ^= stream;
        }
        Some(tag.unwrap_or_else(|| self.tag(data, mask)))
    }

    fn tag(&self, data: &[u8], mask: &[u8]) -> [u8; 4] {
        let mut mac = [0; 16];
        mac[1..14].copy_from_slice(&self.nonce);
        mac[0] = 0x49;
        mac[15] = (data.len() - 3) as u8;
        mac = encrypt(self.key, mac);
        mac[1] ^= 1;
        mac[2] ^= data[0] & 0xe3;
        mac = encrypt(self.key, mac);
        for block in data[3..].chunks(16) {
            for (m, b) in mac.iter_mut().zip(block) {
                *m ^= b;
            }
            mac = encrypt(self.key, mac);
        }
        std::array::from_fn(|i| mac[i] ^ mask[i])
    }
}
