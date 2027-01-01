//! One outstanding flash operation. Array writes become visible at completion.
use mimop::time::Tick;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Operation {
    pub due: Tick,
    start: usize,
    len: usize,
    data: Option<u64>,
}
impl Operation {
    pub fn new(now: Tick, hz: u32, us: u64, start: usize, len: usize, data: Option<u64>) -> Self {
        let ticks = (u64::from(hz) * us).div_ceil(1_000_000).max(1);
        Self {
            due: Tick(now.0.saturating_add(ticks)),
            start,
            len,
            data,
        }
    }
    pub fn overlaps(&self, start: usize, end: usize) -> bool {
        self.start < end && self.start.saturating_add(self.len) > start
    }
    pub fn apply(self, flash: &mut [u8]) {
        let Some(dst) = flash.get_mut(self.start..self.start.saturating_add(self.len)) else {
            return;
        };
        if let Some(value) = self.data {
            for (byte, bits) in dst.iter_mut().zip(value.to_le_bytes()) {
                *byte &= bits;
            }
        } else {
            dst.fill(255)
        }
    }
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
struct Options {
    optr: u32,
    wrp: [u32; 4],
    pcrop: [[u32; 2]; 2],
}
impl Options {
    fn new(dual: bool) -> Self {
        Self {
            optr: if dual { 0xffeff8aa } else { 0xffff_e0aa },
            wrp: [if dual { 255 } else { 63 }; 4],
            pcrop: [[if dual { 65535 } else { 255 }, 0]; 2],
        }
    }
    fn field(&mut self, dual: bool, o: u32) -> Option<(&mut u32, u32)> {
        let page = if dual { 255 } else { 63 };
        let unit = if dual { 65535 } else { 255 };
        Some(match o {
            32 => (&mut self.optr, if dual { 0x0f9f77ff } else { 0x3f4fffff }),
            44 | 48 | 76 | 80 if dual || o < 64 => (
                &mut self.wrp[((o - 44) % 32 / 4 + (o - 44) / 32 * 2) as usize],
                page * 0x10001,
            ),
            36 | 40 | 68 | 72 if dual || o < 64 => (
                &mut self.pcrop[usize::from(o > 64)][usize::from(o % 32 == 8)],
                unit | if o == 40 { 1 << 31 } else { 0 },
            ),
            52 | 56 if !dual => (&mut self.pcrop[1][usize::from(o == 56)], unit),
            _ => return None,
        })
    }
    fn code(&self, dual: bool, i: usize, n: usize) -> bool {
        self.pcrop.iter().enumerate().any(|(bank, &[first, last])| {
            let last = last & 65535;
            let base = if dual { bank * 0x80000 } else { 0 };
            let size = if dual { 8 } else { 512 };
            let (lo, hi) = if first == last {
                (0, 0x80000)
            } else {
                (first as usize * size, (last as usize + 1) * size)
            };
            first <= last && i < base + hi && i + n > base + lo
        })
    }
    fn blocked(&self, dual: bool, i: usize, n: usize) -> bool {
        self.code(dual, i, n)
            || self.wrp.iter().enumerate().any(|(a, &range)| {
                let base = (a / 2) * 0x80000;
                let start = (range & 255) as usize;
                let end = (range >> 16) as usize;
                start <= end && i < base + (end + 1) * 2048 && i + n > base + start * 2048
            })
    }
}
/// RM0444 §3 and RM0351 §3. G071RB single bank or L476RG with DBANK set.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct DoubleWord {
    cr: u32,
    sr: u32,
    key: u8,
    optkey: u8,
    active: Options,
    staged: Options,
    saved: Options,
    dual: bool,
    pub swapped: bool,
    pub launch: bool,
    ecc: u32,
    erased: [u64; 8],
    row: Vec<u32>,
    row_start: usize,
    fast_until: Tick,
    first: Option<(usize, u32)>,
    pending: Option<Operation>,
    #[serde(skip)]
    pub changed: bool,
}
impl DoubleWord {
    pub fn new(dual: bool) -> Self {
        let options = Options::new(dual);
        Self {
            cr: 0xc0000000,
            sr: 0,
            key: 0,
            first: None,
            dual,
            active: options,
            saved: options,
            staged: options,
            optkey: 0,
            swapped: false,
            launch: false,
            ecc: 0,
            erased: [0; 8],
            row: Vec::new(),
            row_start: 0,
            fast_until: Tick(0),
            pending: None,
            changed: false,
        }
    }
}
impl DoubleWord {
    pub fn reset(&self, reload: bool) -> Self {
        let active = if reload { self.saved } else { self.active };
        Self {
            saved: self.saved,
            active,
            staged: active,
            ..Self::new(self.dual)
        }
    }
    pub fn physical(&self, i: usize) -> usize {
        i ^ ((self.swapped as usize) << 19)
    }
    pub fn options(&self) -> u32 {
        self.active.optr
    }
    pub fn low_power_reset(&self, mode: u32) -> bool {
        let bit = if self.dual { 12 } else { 13 };
        self.options() & (1 << (bit + mode.saturating_sub(2))) == 0
    }
    pub fn data_blocked(&mut self, i: usize) -> bool {
        if self.active.code(self.dual, self.physical(i), 1) {
            self.sr |= 1 << 14;
            true
        } else {
            false
        }
    }
    pub fn report_ecc(&mut self, offset: usize, double: bool) -> bool {
        if self.ecc >> 30 != 0 {
            return false;
        }
        let mask = if self.dual { 0xffff8 } else { 0xfff8 };
        self.ecc = (self.ecc & (1 << 24))
            | (self.physical(offset) as u32 & mask)
            | (1 << (30 + u32::from(double)));
        true
    }
    pub fn deadline(&self) -> Option<Tick> {
        self.pending.as_ref().map(|op| op.due)
    }
    pub fn waits(&self, pc: u32, len: usize) -> bool {
        let i = (pc & !0x08000000) as usize;
        let bank = i & !0x7ffff;
        i < len
            && self
                .pending
                .as_ref()
                .is_some_and(|op| op.overlaps(bank, bank + 0x80000))
    }
    pub fn complete(&mut self, now: Tick, flash: &mut [u8]) {
        if self.deadline().is_some_and(|t| t <= now) {
            let op = self.pending.take().unwrap();
            if !self.row.is_empty() {
                if self.row.len() != 64 {
                    self.abort_row(256);
                    return;
                }
                for (word, bytes) in self
                    .row
                    .drain(..)
                    .zip(flash[op.start..op.start + 256].chunks_exact_mut(4))
                {
                    bytes.copy_from_slice(&word.to_le_bytes());
                }
            } else if self.cr & 0x20000 != 0 {
                if self.saved.optr & 255 != 0xaa && self.staged.optr & 255 == 0xaa {
                    let erase = self.staged.pcrop[0][1] >> 31 != 0;
                    for (i, page) in flash.chunks_mut(2048).enumerate() {
                        if erase || !self.saved.code(self.dual, self.physical(i * 2048), 2048) {
                            page.fill(255);
                        }
                    }
                    if erase {
                        self.staged.pcrop = Options::new(self.dual).pcrop;
                    }
                }
                self.saved = self.staged;
                self.cr &= !0x20000;
                if self.saved.optr & 255 == 0xcc {
                    self.cr |= 1 << 30;
                }
            } else {
                if op.data.is_none() && (!self.dual || op.len >= 0x80000) {
                    for p in (op.start..op.start + op.len).step_by(2048) {
                        let p = self.physical(p);
                        self.erased[p >> 17] |= 1 << ((p >> 11) & 63);
                    }
                }
                op.apply(flash);
            }
            self.changed = true;
            self.sr = (self.sr & !65536) | 1;
        }
    }
    pub fn irq(&self) -> bool {
        self.ecc & 0x41000000 == 0x41000000
            || self.sr & (1 << 14) != 0 && self.cr & (1 << 26) != 0
            || self.sr & 1 != 0 && self.cr & (1 << 24) != 0
            || self.sr & 0x3fa != 0 && self.cr & (1 << 25) != 0
    }
    pub fn read(&self, o: u32) -> u32 {
        match o {
            16 => self.sr,
            20 => self.cr,
            24 => self.ecc,
            _ => {
                let mut ovals = self.staged;
                ovals.field(self.dual, o).map_or(0, |(r, _)| *r)
            }
        }
    }
    pub fn write(
        &mut self,
        o: u32,
        v: u32,
        lanes: u32,
        now: Tick,
        hz: u32,
        len: usize,
    ) -> Option<&'static str> {
        let dual = len == 0x100000;
        if self.pending.is_some() {
            return None;
        }
        match o {
            8 => {
                self.key = match (self.key, v, lanes) {
                    (0, 0x45670123, u32::MAX) if self.cr >> 31 != 0 => 1,
                    (1, 0xcdef89ab, u32::MAX) => {
                        self.cr &= !(1 << 31);
                        0
                    }
                    _ => 2,
                }
            }
            12 if self.cr >> 31 == 0 && self.saved.optr & 255 != 0xcc => {
                self.optkey = match (self.optkey, v, lanes) {
                    (0, 0x08192a3b, u32::MAX) if self.cr & (1 << 30) != 0 => 1,
                    (1, 0x4c5d6e7f, u32::MAX) => {
                        self.cr &= !(1 << 30);
                        0
                    }
                    _ => {
                        self.cr |= 1 << 30;
                        2
                    }
                }
            }
            12 => {}
            24 => {
                self.ecc = crate::ip::merge(self.ecc, v, lanes, 1 << 24);
                self.ecc &= !(v & lanes & 0xc0000000);
            }
            16 => self.sr &= !(v & lanes & 0xc3fb),
            20 if self.cr >> 31 == 0 => {
                if v & lanes & 0x30000000 != 0 {
                    return Some("FLASH secure configuration");
                }
                if self.cr >> 30 == 0 {
                    if v & lanes & (1 << 27) != 0 {
                        self.launch = true;
                        return None;
                    }
                    if v & lanes & (1 << 17) != 0 {
                        self.cr |= 1 << 17;
                        self.pending = Some(Operation::new(now, hz, 22082, 0, len, None));
                        self.sr |= 65536;
                        return None;
                    }
                }
                if v & lanes & 0x40000 != 0 && self.cr & 0x40000 == 0 {
                    if hz < 8_000_000 {
                        return Some("FLASH fast row requires HCLK >= 8 MHz");
                    }
                    self.fast_until = Operation::new(now, hz, 7000, 0, 0, None).due;
                }
                if !dual && v & lanes & 0x8800 != 0 {
                    return Some("FLASH bank 2 on G071RB");
                }
                self.cr = crate::ip::merge(self.cr, v, lanes, 0xc7048fff);
                if self.cr >> 31 != 0 {
                    self.cr |= 1 << 30;
                }
                if self.cr & 0x80000001 != 1 && self.first.take().is_some() {
                    self.sr |= 128
                }
                if v & lanes & 65536 != 0 {
                    let bank = if dual { 0x80000 } else { len };
                    let page = ((self.cr >> 3) & 255) as usize;
                    let (i, n, us) = match self.cr & 0x8007 {
                        2 if page < bank / 2048 => (
                            page * 2048 + if self.cr & 2048 != 0 { bank } else { 0 },
                            2048,
                            22000,
                        ),
                        4 => (0, bank, 22000),
                        0x8000 if dual => (bank, bank, 22000),
                        0x8004 if dual => (0, len, 22000),
                        _ => {
                            self.sr |= 128;
                            return None;
                        }
                    };
                    if self.active.blocked(dual, i, n) {
                        self.sr |= 16;
                        return None;
                    }
                    let i = if n == len { i } else { self.physical(i) };
                    self.pending = Some(Operation::new(now, hz, us, i, n, None));
                    self.sr |= 65536;
                }
            }
            20 => {}
            _ => {
                let Some((reg, mask)) = self.staged.field(dual, o) else {
                    return Some("FLASH option or protection register");
                };
                if self.cr >> 30 == 0 {
                    *reg = crate::ip::merge(*reg, v, lanes, mask);
                }
            }
        }
        None
    }
    fn abort_row(&mut self, error: u32) {
        self.row.clear();
        self.pending = None;
        self.sr = (self.sr & !65536) | 512 | error;
    }
    fn fast_store(&mut self, i: usize, n: usize, v: u32, now: Tick, hz: u32, flash: &[u8]) {
        if self.row.len() == 64 || self.pending.is_some() && self.row.is_empty() {
            self.sr |= 128;
            return;
        }
        if self.row.is_empty() {
            self.row_start = i;
            let i = self.physical(i);
            if self.erased[i >> 17] & (1 << ((i >> 11) & 63)) == 0 || self.sr & 0x3fa != 0 {
                self.sr |= 128;
                return;
            }
        }
        if n != 4 {
            self.abort_row(64);
        } else if i != self.row_start + self.row.len() * 4 || self.row_start & 255 != 0 {
            self.abort_row(32);
        } else if now >= self.fast_until {
            self.abort_row(0);
        } else if self.active.blocked(self.dual, self.physical(i), n) {
            self.abort_row(16);
        } else if flash[i..i + n] != [255; 4] {
            self.abort_row(8);
        } else {
            self.row.push(v);
            if self.row.len().is_multiple_of(2) {
                let mut op = Operation::new(now, hz, 20, self.row_start, 256, None);
                if self.row.len() < 64 {
                    op.due = op.due.min(self.fast_until);
                }
                self.pending = Some(op);
                self.sr |= 65536;
            }
        }
    }
    // Standard programming requires consecutive low/high words in one aligned cell.
    pub fn store(&mut self, i: usize, n: usize, v: u32, now: Tick, hz: u32, flash: &[u8]) {
        if self.cr & 0x80040007 == 0x40000 {
            self.fast_store(i, n, v, now, hz, flash);
            return;
        }
        let first = self.first.take();
        if self.cr & 0x80000007 != 1 || self.pending.is_some() {
            self.sr |= 128
        } else if self.active.blocked(self.dual, self.physical(i), n) {
            self.sr |= 16;
        } else if n != 4 {
            self.sr |= 64
        } else if let Some((j, lo)) = first {
            if j.checked_add(4) != Some(i) {
                self.sr |= 128;
                return;
            }
            let value = u64::from(lo) | (u64::from(v) << 32);
            if value != 0 && flash[j..j + 8] != [255; 8] {
                self.sr |= 8;
                return;
            }
            self.pending = Some(Operation::new(now, hz, 82, j, 8, Some(value)));
            self.sr |= 65536;
        } else if i & 7 != 0 {
            self.sr |= 32
        } else {
            self.first = Some((i, v))
        }
    }
}
