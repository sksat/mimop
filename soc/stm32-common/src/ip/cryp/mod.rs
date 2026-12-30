//! STM32H753 rev V cryptographic processor (RM0433 §35).
use crate::ip::crypto;
use serde::{Deserialize, Serialize};
mod modes;
mod schedule;
#[cfg(test)]
mod tests;

const CR: u32 = 0;
const SR: u32 = 4;
const DIN: u32 = 8;
const DOUT: u32 = 12;
const DMACR: u32 = 16;
const IMSCR: u32 = 20;
const RISR: u32 = 24;
const MISR: u32 = 28;
const KEY: u32 = 0x20;
const IV: u32 = 0x40;
const CONTEXT: u32 = 0x50;
const LAST: u32 = 0x8c;
const DECRYPT: u32 = 4;
const FLUSH: u32 = 1 << 14;
const EN: u32 = 1 << 15;
const MODE_LOW: u32 = 7 << 3;
const MODE_HIGH: u32 = 1 << 19;
const DATATYPE: u32 = 3 << 6;
const KEYSIZE: u32 = 3 << 8;
const PHASE: u32 = 3 << 16;
const NPBLB: u32 = 15 << 20;
const CONFIG: u32 = DECRYPT | MODE_LOW | MODE_HIGH | DATATYPE | KEYSIZE | EN | PHASE | NPBLB;
const IFEM: u32 = 1;
const IFNF: u32 = 2;
const OFNE: u32 = 4;
const OFFU: u32 = 8;
const BUSY: u32 = 16;
const ECB: u32 = 4;
const CBC: u32 = 5;
const CTR: u32 = 6;
const PREPARE: u32 = 7;
const GCM: u32 = 8;
const CCM: u32 = 9;
const INIT: u32 = 0;
const HEADER: u32 = 1;
const PAYLOAD: u32 = 2;
const FINAL: u32 = 3;
const INPUT: u32 = 1;
const OUTPUT: u32 = 2;
pub fn implemented(offset: u32) -> bool {
    offset <= LAST && offset.is_multiple_of(4)
}

#[derive(Default, Debug, Clone, Serialize, Deserialize)]
struct Fifo {
    words: [u32; 8],
    len: usize,
}
impl Fifo {
    fn push(&mut self, v: u32) {
        self.words[self.len] = v;
        self.len += 1
    }
    fn pop(&mut self) -> u32 {
        if self.len == 0 {
            return 0;
        }
        let v = self.words[0];
        self.len -= 1;
        self.words.rotate_left(1);
        self.words[self.len] = 0;
        v
    }
}
#[derive(Default, Debug, Clone, Serialize, Deserialize)]
pub struct Cryp {
    cr: u32,
    dma: u32,
    mask: u32,
    key: [u32; 8],
    iv: [u32; 4],
    // RM0433 §35.7.21–22: MAC, counter, H and encrypted J0.
    context: [u128; 4],
    restored: u16,
    authenticated_mode: u32,
    last_phase: u32,
    final_blocks: u8,
    swapped_final: bool,
    input: Fifo,
    output: Fifo,
    block: u128,
    work: u64,
    start: u64,
    divider: u64,
}
impl Cryp {
    fn mode(&self) -> u32 {
        ((self.cr & MODE_LOW) >> 3) | ((self.cr & MODE_HIGH) >> 16)
    }
    fn phase(&self) -> u32 {
        (self.cr & PHASE) >> 16
    }
    fn size(&self) -> u32 {
        (self.cr & KEYSIZE) >> 8
    }
    fn reserved(&self) -> bool {
        self.mode() > CCM || self.size() == 3
    }
    fn datatype(&self) -> u32 {
        (self.cr & DATATYPE) >> 6
    }
    fn enabled(&self) -> bool {
        self.cr & EN != 0
    }
    fn busy(&self) -> bool {
        self.work != 0
    }
    fn raw(&self) -> u32 {
        u32::from(self.input.len < 4) | u32::from(self.output.len > 0) << 1
    }
    fn masked(&self) -> u32 {
        self.raw() & self.mask & (OUTPUT | u32::from(self.enabled()))
    }
    pub fn irq(&self) -> bool {
        self.masked() != 0
    }
    /// §35.5. A burst reserves four words. A single request needs one.
    pub fn request(&self, input: bool, words: usize) -> bool {
        if input {
            self.dma & INPUT != 0 && self.enabled() && 8 - self.input.len >= words
        } else {
            self.enabled() && self.dma & OUTPUT != 0 && self.output.len >= words
        }
    }
    pub fn stop_input_dma(&mut self) {
        self.dma &= !INPUT
    }
    pub fn read_at(&mut self, o: u32, now: u64) -> u32 {
        match o {
            CR => self.cr,
            SR => {
                (IFEM * u32::from(self.input.len == 0))
                    | (IFNF * u32::from(self.input.len < 8))
                    | (OFNE * u32::from(self.output.len != 0))
                    | (OFFU * u32::from(self.output.len == 8))
                    | (BUSY * u32::from(self.busy()))
            }
            DIN if !self.enabled() => self.input.pop(),
            DOUT => {
                let v = self.output.pop();
                self.schedule(now);
                crypto::swap(self.datatype(), v)
            }
            DMACR => self.dma,
            IMSCR => self.mask,
            RISR => self.raw(),
            MISR => self.masked(),
            IV..CONTEXT if !self.busy() => self.iv[((o - IV) / 4) as usize],
            CONTEXT..=LAST => {
                (self.context[((o - CONTEXT) / 16) as usize] >> (96 - (o % 16) * 8)) as u32
            }
            _ => 0,
        }
    }
    pub fn write_at(&mut self, o: u32, v: u32, now: u64) -> Result<(), &'static str> {
        match o {
            CR => self.configure(v)?,
            DMACR => self.dma = v & 3,
            IMSCR => self.mask = v & 3,
            DIN => {
                if self.input.len == 8 {
                    return Err("CRYP input FIFO overflow");
                }
                if !self.reserved() && self.mode() >= GCM && self.phase() == FINAL {
                    self.check_final(self.input.len + 1)?;
                }
                self.input.push(v);
            }
            KEY..IV if !self.busy() => self.key[((o - KEY) / 4) as usize] = v,
            IV..CONTEXT if !self.busy() => self.iv[((o - IV) / 4) as usize] = v,
            CONTEXT..=LAST if !self.busy() && !self.enabled() => {
                let i = (o - CONTEXT) / 4;
                let x = &mut self.context[(i / 4) as usize];
                let shift = 96 - 32 * (i % 4);
                *x = (*x & !(0xffffffffu128 << shift)) | ((v as u128) << shift);
                self.restored |= 1 << i;
            }
            _ => {}
        }
        self.schedule(now);
        Ok(())
    }
    /// §35.4.8 permits one extra GCM block. Rev V does not specify
    /// how DATATYPE applies to the intermediate ciphertext.
    fn check_final(&self, queued: usize) -> Result<(), &'static str> {
        let blocks = usize::from(self.final_blocks) + queued.div_ceil(4);
        if blocks > 1 && (self.swapped_final || self.datatype() != 0) {
            return Err("CRYP rev V: ambiguous DATATYPE for second final block");
        }
        if blocks > 2 || blocks > 1 && self.mode() == CCM {
            return Err("CRYP unexpected extra final block");
        }
        Ok(())
    }
    fn configure(&mut self, v: u32) -> Result<(), &'static str> {
        let old = self.cr;
        self.cr = if self.busy() {
            (old & !EN) | (v & EN)
        } else {
            v & CONFIG
        };
        if self.enabled() && self.reserved() {
            self.cr = old;
            return Err("CRYP reserved ALGOMODE or KEYSIZE");
        }
        // §35.7.1 explicitly makes FFLUSH ineffective with CRYPEN set.
        if v & FLUSH != 0 && !self.enabled() {
            self.input = Fifo::default();
            self.output = Fifo::default();
        }
        if !self.enabled() || self.busy() {
            return Ok(());
        }
        let mode = self.mode();
        if mode < GCM {
            // Embassy also writes the context bank for unauthenticated ciphers.
            self.restored = 0;
        } else {
            let required = if mode == GCM { 0xffff } else { 0xff };
            let complete = self.restored & required == required;
            if self.phase() == INIT {
                self.authenticated_mode = 0;
                self.restored = 0;
                if !complete || !self.initial_context(mode) {
                    return Ok(());
                }
            }
            if complete {
                self.authenticated_mode = mode;
                self.last_phase = INIT;
                self.final_blocks = 0;
                self.swapped_final = false;
                self.restored = 0;
                // CCM must remain ready for B0 even when a driver could resume at HEADER.
                if mode == GCM && self.phase() == INIT {
                    self.cr &= !EN;
                    return Ok(());
                }
            }
            if self.phase() == FINAL
                && self.input.len != 0
                && let Err(reason) = self.check_final(self.input.len)
            {
                self.cr = old;
                return Err(reason);
            }
            if self.phase() != INIT
                && (self.restored != 0
                    || self.authenticated_mode != mode
                    || self.phase() < self.last_phase
                        && !(mode == CCM
                            && self.phase() == HEADER
                            && self.last_phase == PAYLOAD
                            && self.cr & DECRYPT != 0))
            {
                self.cr = old;
                return Err("CRYP phase requires initialization or restored context");
            }
        }
        Ok(())
    }
}
