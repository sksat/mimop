use super::*;
const HWSTKEN: u32 = 1;
const INESTEN: u32 = 2;
const GIHWSTKNEN: u32 = 32;
pub(super) const INTSYSCR_MASK: u32 = HWSTKEN | INESTEN | GIHWSTKNEN;
const SLEEPDEEP: u32 = 4;
const SLEEPONEXIT: u32 = 2;
const WFITOWFE: u32 = 8;
const SEVONPEND: u32 = 16;
const SETEVENT: u32 = 32;
const MTVEC_MODE: u32 = 1;
const MTVEC_ABS: u32 = 2;
const SAVED: [usize; 16] = [1, 5, 6, 7, 10, 11, 12, 13, 14, 15, 16, 17, 28, 29, 30, 31];
#[derive(serde::Serialize, serde::Deserialize, Default, Debug, Clone, PartialEq, Eq)]
struct Frame {
    id: u8,
    epc: u32,
    cause: u32,
    tval: u32,
    status: u32,
    hpe: Option<[u32; 16]>,
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq)]
/// Programmable fast interrupt controller and hardware stack.
pub struct Pfic {
    /// Set by a keyed system reset request.
    pub reset_requested: bool,
    enabled: u128,
    pending: u128,
    active: u128,
    level: u128,
    #[serde(with = "mimop::state::array")]
    priority: [u8; 256],
    threshold: u8,
    ids: [u8; 4],
    addresses: [u32; 4],
    control: u32,
    event: bool,
    sleep: Option<bool>,
    stack: Vec<Frame>,
}

impl Default for Pfic {
    fn default() -> Self {
        Self {
            reset_requested: false,
            enabled: 12,
            pending: 0,
            active: 0,
            level: 0,
            priority: [0; 256],
            threshold: 0,
            ids: [0; 4],
            addresses: [0; 4],
            control: 0,
            event: false,
            sleep: None,
            stack: Vec::new(),
        }
    }
}

impl Pfic {
    /// Latch an external event for WFE.
    pub fn signal_event(&mut self) {
        self.event = true
    }
    fn latch(&mut self, bits: u128) {
        if bits & !self.pending != 0 && self.control & SEVONPEND != 0 {
            self.event = true
        }
        self.pending |= bits;
    }

    /// Latch an interrupt request.
    pub fn pend(&mut self, id: u8) {
        self.latch(1 << id)
    }

    /// Deassert peripheral levels while retaining latched requests.
    pub fn release_lines(&mut self, mask: u64) {
        self.level &= !u128::from(mask);
    }

    /// Update a peripheral interrupt line.
    pub fn line(&mut self, id: u8, high: bool) {
        let bit = 1 << id;
        if high {
            self.level |= bit;
            self.latch(bit & !self.active)
        } else {
            self.level &= !bit
        }
    }

    /// Read or write a register or memory location in little-endian order.
    pub fn access(&mut self, a: u32, n: usize, w: Option<u32>) -> Result<u32, String> {
        if !matches!(n, 1 | 2 | 4) || !a.is_multiple_of(n as u32) {
            return Err(format!("PFIC access +{a:#x} width {n}"));
        }
        let shift = (a % 4) * 8;
        let mask = (u32::MAX >> (32 - n * 8)) << shift;
        let v = (w.unwrap_or(0) << shift) & mask;
        let merge = |old: u32| {
            if w.is_some() {
                old & !mask | v & mask
            } else {
                old
            }
        };
        let index = ((a / 4) % 4) as usize;
        let bits = ((v & mask) as u128) << (32 * index);
        let word = |s: u128| (s >> (32 * index)) as u32;
        let d = self.stack.len();
        let value = match a & !3 {
            0..=12 if w.is_none() => word(self.enabled),
            0x20..=0x2c if w.is_none() => word(self.pending),
            0x40 => {
                self.threshold = merge(self.threshold as u32) as u8 & 0xe0;
                self.threshold as u32
            }
            0x48 => {
                self.reset_requested |= v == 0xbeef0080;
                0
            }
            0x4c if w.is_none() => {
                ((self.pending != 0) as u32) << 9 | ((d != 0) as u32) << 8 | ((1 << d) - 1)
            }
            0x50 => {
                self.ids = merge(u32::from_le_bytes(self.ids)).to_le_bytes();
                u32::from_le_bytes(self.ids)
            }
            0x60..=0x6c => {
                self.addresses[index] = merge(self.addresses[index]);
                self.addresses[index]
            }
            0x100..=0x10c => {
                self.enabled |= bits;
                0
            }
            0x180..=0x18c => {
                self.enabled = self.enabled & !bits | 12;
                0
            }
            0x200..=0x20c => {
                self.latch(bits);
                0
            }
            0x280..=0x28c => {
                self.pending &= !bits;
                self.latch(self.level & !self.active);
                0
            }
            0x300..=0x30c if w.is_none() => word(self.active),
            0x400..=0x4fc => {
                let start = ((a & !3) - 0x400) as usize;
                let p = &mut self.priority[start..start + 4];
                let val = merge(u32::from_le_bytes(p.try_into().unwrap())) & 0xe0e0e0e0;
                p.copy_from_slice(&val.to_le_bytes());
                val
            }
            0xd10 => {
                self.reset_requested |= v >> 31 != 0;
                let c = merge(self.control) & 0x7fffffff;
                if c & !(SLEEPDEEP | SLEEPONEXIT | WFITOWFE | SEVONPEND | SETEVENT) != 0 {
                    return Err(format!("PFIC SCTLR unsupported {c:#x}"));
                }
                self.event |= c & SETEVENT != 0;
                self.control = c & !SETEVENT;
                self.control
            }
            _ => return Err(format!("unsupported PFIC register +{a:#x}")),
        };
        Ok((value & mask) >> shift)
    }

    fn choose(&self, status: u32, config: u32) -> Option<u8> {
        let mut bits = self.pending & self.enabled & !self.active;
        if bits & 4 != 0 {
            return Some(2);
        }
        if status & MIE == 0 || config & GIHWSTKNEN != 0 || self.stack.len() == 2 {
            return None;
        }
        let mut best = None;
        while bits != 0 {
            let id = bits.trailing_zeros() as u8;
            bits &= bits - 1;
            let p = self.priority[id as usize];
            if self.threshold != 0 && p >= self.threshold {
                continue;
            }
            if let Some(f) = self.stack.last()
                && (config & INESTEN == 0
                    || f.id < 12
                    || p & 128 >= self.priority[f.id as usize] & 128)
            {
                continue;
            }
            best = Some(best.map_or((p, id), |old: (u8, u8)| old.min((p, id))));
        }
        best.map(|(_, id)| id)
    }
}

impl Pfic {
    pub(super) fn interrupt_pending(&self) -> bool {
        self.pending & self.enabled != 0
    }
}

impl Hart {
    /// Whether a wait instruction has requested clock gating.
    pub fn deep_sleeping(&self) -> bool {
        self.pfic.control & SLEEPDEEP != 0 && self.sleeping()
    }
    /// Whether the hart is waiting for an interrupt or event.
    #[inline]
    pub fn sleeping(&self) -> bool {
        self.pfic.sleep.is_some()
    }

    /// Whether repeated CPU boundaries have no effect until the next peripheral event.
    pub fn idle_until_event(&self) -> bool {
        self.sleeping()
            && !(self.pfic.sleep == Some(true) && self.pfic.event)
            && self.pfic.choose(self.status, self.intsyscr).is_none()
            && !self.pfic.reset_requested
    }

    pub(super) fn wait(&mut self) {
        let event = self.pfic.control & WFITOWFE != 0;
        if !event || !std::mem::take(&mut self.pfic.event) {
            self.pfic.sleep = Some(event)
        }
    }

    #[inline]
    pub(super) fn boundary(&mut self, b: &mut impl Bus) -> Result<bool, String> {
        if self.pfic.interrupt_pending()
            && let Some(id) = self.pfic.choose(self.status, self.intsyscr)
        {
            self.enter(b, id, 0x80000000 | id as u32)?;
            return Ok(true);
        }
        if self.pfic.sleep == Some(true) && std::mem::take(&mut self.pfic.event) {
            self.pfic.sleep = None
        }
        Ok(self.sleeping())
    }

    pub(super) fn enter(&mut self, b: &mut impl Bus, id: u8, cause: u32) -> Result<(), String> {
        let p = &mut self.pfic;
        if p.stack.len() == 2 {
            return Err(format!("V4C HPE/nesting overflow on vector {id}"));
        }
        let slot = (self.vector & !(MTVEC_MODE | MTVEC_ABS))
            .wrapping_add((self.vector & MTVEC_MODE) * 4 * id as u32);
        let target = if let Some(i) = (0..4).find(|&i| p.ids[i] == id && p.addresses[i] & 1 != 0) {
            p.addresses[i] & !1
        } else if self.vector & MTVEC_ABS != 0 {
            b.access(slot, 4, None)?
        } else {
            slot
        };
        p.stack.push(Frame {
            id,
            epc: self.epc,
            cause: self.cause,
            tval: self.tval,
            status: self.status,
            hpe: (self.intsyscr & HWSTKEN != 0).then(|| SAVED.map(|i| self.x[i])),
        });
        p.sleep = None;
        p.pending &= !(1 << id);
        p.active |= 1 << id;
        self.epc = self.pc;
        self.pc = target;
        self.cause = cause;
        self.tval = 0;
        self.status = MPP
            | if self.status & MIE != 0 {
                MIE | MPIE
            } else {
                0
            };
        if p.stack.len() == 2 || self.intsyscr & INESTEN == 0 {
            self.status &= !MIE
        }
        Ok(())
    }

    pub(super) fn resume(&mut self, b: &mut impl Bus) -> Result<(), String> {
        if self.status & MPP != MPP {
            return Err("unsupported mret to U mode".into());
        }
        self.pc = self.epc;
        self.status = MPP | MPIE | ((self.status & MPIE) >> 4);
        let p = &mut self.pfic;
        if let Some(f) = p.stack.pop() {
            if self.intsyscr & GIHWSTKNEN == 0
                && let Some(saved) = f.hpe
            {
                for (i, v) in SAVED.into_iter().zip(saved) {
                    self.x[i] = v
                }
            }
            p.active &= !(1 << f.id);
            p.latch(p.level & !p.active);
            if !p.stack.is_empty() {
                self.epc = f.epc;
                self.cause = f.cause;
                self.tval = f.tval;
                self.status = (self.status & MIE) | (f.status & !MIE)
            } else if p.control & SLEEPONEXIT != 0 {
                p.sleep = Some(false)
            }
        }
        self.intsyscr &= !GIHWSTKNEN;
        self.boundary(b)?;
        Ok(())
    }
}

impl Hart {
    /// Check register masks and the correspondence between active vectors and stack frames.
    pub fn valid_state(&self) -> bool {
        let p = &self.pfic;
        let mut active = 0u128;
        for f in &p.stack {
            if f.id >= 128 || active & (1 << f.id) != 0 || f.status & !(MIE | MPIE | MPP) != 0 {
                return false;
            }
            active |= 1 << f.id;
        }
        active == p.active
            && p.stack.len() <= 2
            && p.enabled & 12 == 12
            && p.control & !(SLEEPDEEP | SLEEPONEXIT | WFITOWFE | SEVONPEND) == 0
            && p.priority.iter().all(|v| v & 31 == 0)
            && p.threshold & 31 == 0
            && self.pc & 1 == 0
            && self.x[0] == 0
            && self.intsyscr & !INTSYSCR_MASK == 0
            && self.corecfg & !CORECFGR_MASK == 0
            && self.status & !(MIE | MPIE | MPP) == 0
    }
}

// QingKe V4 §3. Deassertion leaves already latched requests pending.
#[test]
fn grouped_line_release() {
    let mut p = Pfic::default();
    for id in [17, 20, 21, 29, 40, 41, 46] {
        p.line(id, true);
    }
    let mut expected = p.clone();
    let mut mask = 0;
    for id in [17, 20, 21, 40, 41, 46] {
        expected.line(id, false);
        mask |= 1 << id;
    }
    p.release_lines(mask);
    assert_eq!(p, expected);
}
