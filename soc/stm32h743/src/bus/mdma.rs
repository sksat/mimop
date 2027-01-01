//! RM0433 Rev 9 §14.2 p.611, §14.3.9 Table 106 pp.617–618,
//! §§8.7.28, 8.7.40 pp.431, 453.
//! Requests drain synchronously. Only the live registers
//! and the block reload count survive an instruction boundary.
use super::{AccessWidth, Stm32h743Bus, m};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

const ISR: usize = 0;
const IFCR: usize = 1;
const ESR: usize = 2;
const CR: usize = 3;
const TCR: usize = 4;
const BNDTR: usize = 5;
const SAR: usize = 6;
const DAR: usize = 7;
const BRUR: usize = 8;
const LAR: usize = 9;
const TBR: usize = 10;
const MAR: usize = 12;
const MDR: usize = 13;
const MASK: [u32; 14] = [
    31, 0, 0xfff, 0x70ff, !0, 0xfffdffff, !0, !0, !0, !7, 0x3003f, 0, !0, !0,
];
const COUNT: u32 = 0x1ffff;
const SWRM: u32 = 1 << 30;
const SWRQ: u32 = 1 << 16;
const TE: u32 = 1;
const CTC: u32 = 2;
const BRT: u32 = 4;
const BT: u32 = 8;
const TC: u32 = 16;

#[derive(Default, Clone, Copy, Debug, Serialize, Deserialize)]
struct Channel {
    reg: [u32; 14],
    reload: u32,
}

#[derive(Default, Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Mdma {
    channels: [Channel; 16],
    #[serde(skip)]
    pending: u16,
    #[serde(skip)]
    hardware: u16,
    #[serde(skip)]
    active: Option<usize>,
}

pub(super) fn implemented(offset: u32) -> bool {
    offset == 0 || ((64..0x438).contains(&offset) && matches!(offset % 64, 0..=40 | 48 | 52))
}

fn decode(offset: u32) -> (usize, usize) {
    ((offset / 64 - 1) as usize, (offset % 64 / 4) as usize)
}

impl Mdma {
    pub(crate) fn registers(&self) -> [[u32; 14]; 16] {
        self.channels.map(|c| c.reg)
    }

    fn gisr(&self) -> u32 {
        self.channels.iter().enumerate().fold(0, |bits, (i, c)| {
            bits | (u32::from(c.reg[ISR] & (c.reg[CR] >> 1) != 0) << i)
        })
    }

    pub(super) fn read(&self, offset: u32) -> u32 {
        if offset == 0 {
            return self.gisr();
        }
        let (i, r) = decode(offset);
        let active = self.active == Some(i) || self.pending & (1 << i) != 0;
        self.channels[i].reg[r] | (u32::from(r == ISR && active) << 16)
    }

    pub(super) fn valid(&self) -> bool {
        self.channels.iter().all(|c| {
            let n = c.reg[BNDTR] & COUNT;
            c.reg.iter().zip(MASK).all(|(&v, mask)| v & !mask == 0)
                && (c.reg[ISR] & TE != 0 || c.reg[ESR] == 0)
                && c.reload <= COUNT
                && n <= c.reload
                && (c.reg[CR] & 1 == 0 || c.reg[TCR] & SWRM != 0 || c.reg[TBR] & 63 <= 29)
        })
    }

    fn next(&self) -> Option<usize> {
        if self.pending == 0 {
            return None;
        }
        if self.pending.is_power_of_two() {
            return Some(self.pending.trailing_zeros() as usize);
        }
        (0..16)
            .filter(|i| self.pending & (1 << i) != 0)
            .max_by_key(|&i| ((self.channels[i].reg[CR] >> 6) & 3, 15 - i))
    }
}

enum Error {
    Fault(u32),
    Unsupported(&'static str),
}
type Result<T> = std::result::Result<T, Error>;
fn fault(a: u32, write: bool) -> Error {
    Error::Fault((a & 127) | ((write as u32) << 7))
}

fn step(mode: u32, offset: u32, field: &'static str) -> Result<u32> {
    let n = 1u32 << (offset & 3);
    match mode & 3 {
        0 => Ok(0),
        2 => Ok(n),
        3 => Ok(n.wrapping_neg()),
        _ => Err(Error::Unsupported(field)),
    }
}

impl Stm32h743Bus {
    pub(crate) fn mdma_line(&self) -> bool {
        self.rcc.mdma_enabled() && self.mdma.gisr() != 0
    }

    fn mdma_halt(&mut self, i: usize, reason: &str) {
        self.attention
            .set_unsupported_if_absent(|| format!("unsupported: MDMA channel {i} {reason}"));
    }

    /// Assert one of the RM0433 Table 106 hardware request inputs.
    pub fn mdma_request(&mut self, source: u8) {
        if source > 29 || !self.rcc.mdma_enabled() {
            return;
        }
        for (i, c) in self.mdma.channels.iter().enumerate() {
            if c.reg[CR] & 1 != 0
                && c.reg[TCR] & SWRM == 0
                && c.reg[TBR] & 63 == u32::from(source)
                && self.mdma.active != Some(i)
            {
                self.mdma.hardware |= 1 << i;
                self.mdma.pending |= 1 << i;
            }
        }
        if self.mdma.pending != 0 && self.mdma.active.is_none() {
            self.service_mdma();
        }
    }
    fn mdma_level(&self, source: u32) -> bool {
        match source {
            0..=15 => self.dma[source as usize / 8].stream_flags(source as usize % 8) & 32 != 0,
            24..=26 => self
                .dma2d
                .as_ref()
                .is_some_and(|d| d.flags() & [16, 2, 4][source as usize - 24] != 0),
            22 | 23 => self.qspi.mdma_flags() & (1 << (24 - source)) != 0,
            _ => false,
        }
    }
    pub(super) fn write_mdma(&mut self, offset: u32, value: u32, lanes: u32) {
        if offset == 0 {
            return;
        }
        let (i, r) = decode(offset);
        if self.mdma.active == Some(i) {
            self.mdma_halt(i, "CxDAR active channel self-write");
            return;
        }
        self.lines_dirty |= matches!(r, CR | IFCR);
        let c = &mut self.mdma.channels[i];
        let old = c.reg[r];
        let v = (old & !lanes) | (value & lanes);
        match r {
            ISR | ESR => return,
            IFCR => {
                c.reg[ISR] &= !(value & lanes);
                if value & lanes & TE != 0 {
                    c.reg[ESR] = 0;
                }
                return;
            }
            CR => {
                if v & 1 != 0 && c.reg[TCR] & SWRM == 0 && c.reg[TBR] & 63 > 29 {
                    self.mdma_halt(i, "reserved CxTBR.TSEL");
                    return;
                }
                let protected = if old & 1 != 0 { 0x70c0 } else { 0 };
                c.reg[CR] = (v & MASK[CR] & !protected) | (old & protected);
                if v & 1 == 0 {
                    self.mdma.pending &= !(1 << i);
                    self.mdma.hardware &= !(1 << i);
                    if old & 1 != 0 {
                        c.reg[ISR] |= CTC;
                    }
                    return;
                }
                if v & SWRQ == 0 {
                    let source = c.reg[TBR] & 63;
                    if old & 1 != 0 || c.reg[TCR] & SWRM != 0 || !self.mdma_level(source) {
                        return;
                    }
                    self.mdma.hardware |= 1 << i;
                }
                self.mdma.pending |= 1 << i;
            }
            _ => {
                if c.reg[CR] & 1 == 0 {
                    c.reg[r] = v & MASK[r];
                    if r == BNDTR {
                        c.reload = v & COUNT;
                    }
                }
                return;
            }
        }
        if self.mdma.active.is_some() {
            return;
        }
        self.service_mdma();
    }

    fn service_mdma(&mut self) {
        // MMIO destinations can post SWRQs to other channels. Arbitrate at
        // buffer boundaries without recursive entry into the transfer engine.
        self.lines_dirty = true;
        let mut visited = BTreeSet::new();
        let mut serviced = 0u16;
        while let Some(i) = self.mdma.next() {
            self.mdma.pending &= !(1 << i);
            if serviced & (1 << i) != 0 {
                self.mdma_halt(i, "CxCR.SWRQ cycle");
                self.mdma.pending = 0;
                self.mdma.hardware = 0;
                break;
            }
            self.mdma.active = Some(i);
            let mut c = self.mdma.channels[i];
            let hw = self.mdma.hardware & (1 << i) != 0;
            let mut result = c.buffer(self, i, &mut visited);
            if hw && !matches!(result, Ok(true)) {
                self.mdma.hardware &= !(1 << i);
                let regs = &self.mdma.channels[i].reg;
                let (mask, data) = (regs[MAR], regs[MDR]);
                if result.is_ok()
                    && mask != 0
                    && self.mdma_access(mask, 4, false, Some(data.into())).is_err()
                {
                    result = Err(Error::Fault(1 << 9));
                }
            }
            self.mdma.active = None;
            if matches!(result, Ok(true)) {
                self.mdma.pending |= 1 << i;
            } else {
                serviced |= 1 << i;
            }
            if let Err(error) = result {
                c.reg[CR] &= !1;
                match error {
                    Error::Fault(esr) => {
                        c.reg[ISR] |= TE;
                        c.reg[ESR] = esr;
                    }
                    Error::Unsupported(reason) => self.mdma_halt(i, reason),
                }
            }
            self.mdma.channels[i] = c;
            if self.attention.has_unsupported() {
                self.mdma.pending = 0;
                self.mdma.hardware = 0;
                break;
            }
        }
    }

    // Only TCM is on the AHBS port. The CPU MPU and lenient MMIO overlay
    // do not participate in master transactions (RM0433 Rev 9 §2.1, §14.5).
    fn mdma_access(&mut self, a: u32, size: u32, ahb: bool, data: Option<u64>) -> Result<u64> {
        let write = data.is_some();
        if !a.is_multiple_of(size) || (ahb && size == 8) {
            return Err(Error::Fault((1 << 10) | ((write as u32) << 7)));
        }
        if let Some((i, pos)) = m::window(a, size) {
            if i == 0
                && let Some(value) = data
            {
                if ahb {
                    return Err(fault(a, true));
                }
                let bytes = value.to_le_bytes();
                self.flash_write::<false>(
                    a,
                    crate::flash_interface::Write::Memory(pos, &bytes[..size as usize]),
                )
                .map_err(|_| fault(a, true))?;
                return Ok(0);
            }
            if i == 0 && !self.flash_if.readable(pos, size as usize) {
                return Err(Error::Unsupported("FLASH busy or ECC error"));
            }
            if (i == 6 && self.rtc.sram_locked) || ahb != matches!(i, 1 | 2) {
                return Err(fault(a, write));
            }
            if i != 0 && !self.ram_checks.is_empty() {
                let value = self.ecc_access(i, pos, size as usize, write);
                if !write {
                    return Ok(value);
                }
            }
            let bytes = &mut self.memory[i][pos..pos + size as usize];
            if let Some(v) = data {
                bytes.copy_from_slice(&v.to_le_bytes()[..size as usize]);
                return Ok(0);
            }
            let mut buf = [0; 8];
            buf[..size as usize].copy_from_slice(bytes);
            return Ok(u64::from_le_bytes(buf));
        }
        if !ahb && !write && a >> 28 == 9 {
            return self
                .mapped_qspi(a, size as usize)
                .ok_or_else(|| fault(a, false));
        }
        if !ahb && matches!(a >> 28, 6..=8 | 12 | 13) {
            let width = match size {
                1 => AccessWidth::Byte,
                2 => AccessWidth::HalfWord,
                _ => AccessWidth::Word,
            };
            let mut out = 0;
            for pos in (0..size).step_by(4) {
                let v = self
                    .external_access(a + pos, width, data.map(|d| (d >> (pos * 8)) as u32))
                    .map_err(|_| fault(a + pos, write))?;
                out |= u64::from(v) << (pos * 8);
            }
            return Ok(out);
        }
        if ahb || !(0x40000000..0x60000000).contains(&a) {
            return Err(fault(a, write));
        }
        if write
            && matches!(
                (a & !3).wrapping_sub(m::RCC_BASE),
                crate::rcc::registers::AHB3RSTR | crate::rcc::registers::AHB3ENR
            )
        {
            return Err(Error::Unsupported("CxDAR RCC MDMA reset/clock write"));
        }
        let width = match size {
            1 => AccessWidth::Byte,
            2 => AccessWidth::HalfWord,
            4 => AccessWidth::Word,
            _ => return Err(fault(a, write)),
        };
        if let Some(v) = data {
            self.write(a, width, v as u32).map_err(|_| fault(a, true))?;
            if let Some(reason) = self.attention.take_unsupported() {
                let channel = self.mdma.active.expect("MDMA request");
                self.mdma_halt(channel, &format!("CxDAR {a:#010x} {reason}"));
                return Err(Error::Unsupported("CxDAR peripheral write"));
            }
            Ok(0)
        } else {
            self.read(a, width)
                .map(u64::from)
                .map_err(|_| fault(a, false))
        }
    }
}

impl Channel {
    // True keeps the current request eligible for the next arbitration.
    fn buffer(
        &mut self,
        bus: &mut Stm32h743Bus,
        channel: usize,
        visited: &mut BTreeSet<(usize, u32)>,
    ) -> Result<bool> {
        let mode = (self.reg[TCR] >> 28) & 3;

        let n = self.reg[BNDTR] & COUNT;
        if n == 0 {
            return Ok(false);
        }
        if n > 65536 {
            return Err(Error::Unsupported("CxBNDTR.BNDT > 65536"));
        }
        // SAR/DAR and BNDT reflect the last completed buffer on TE.
        let mut buffer = *self;
        let len = buffer.transfer(bus, n, mode == 0)?;
        *self = buffer;
        self.reg[ISR] |= TC;
        self.reg[BNDTR] -= len;
        if len < n {
            return Ok(mode != 0);
        }
        self.reg[ISR] |= BT;
        if self.reg[BNDTR] >> 20 != 0 {
            self.reg[BNDTR] = self.reg[BNDTR] - (1 << 20) + self.reload;
            for (r, shift, bit) in [(SAR, 0, 18), (DAR, 16, 19)] {
                let delta = (self.reg[BRUR] >> shift) & 65535;
                self.reg[r] = if self.reg[BNDTR] & (1 << bit) == 0 {
                    self.reg[r].wrapping_add(delta)
                } else {
                    self.reg[r].wrapping_sub(delta)
                };
            }
            return Ok(mode >= 2);
        }
        self.reg[ISR] |= BRT;
        let link = self.reg[LAR];
        if link == 0 {
            self.reg[ISR] |= CTC;
            self.reg[CR] &= !1;
            return Ok(false);
        }
        if mode == 3 && !visited.insert((channel, link)) {
            return Err(Error::Unsupported("CxLAR circular list"));
        }
        let old = self.reg[TCR];
        self.load(bus, link)?;
        if mode == 3 && (old ^ self.reg[TCR]) & (7 << 28) != 0 {
            return Err(Error::Unsupported(
                "CxTCR.TRGM or SWRM changed during whole-channel transfer",
            ));
        }
        Ok(mode == 3)
    }

    fn load(&mut self, bus: &mut Stm32h743Bus, a: u32) -> Result<()> {
        // RM0433 Rev 9 §14.3.13. The reserved word between TBR and MAR occupies a slot.
        let mut regs = self.reg;
        for r in TCR..=MDR {
            let addr = a.wrapping_add(4 * (r - TCR) as u32);
            regs[r] = bus
                .mdma_access(addr, 4, false, None)
                .map_err(|_| Error::Fault(1 << 8))? as u32
                & MASK[r];
        }
        if regs[TCR] & SWRM == 0 && regs[TBR] & 63 > 29 {
            return Err(Error::Unsupported("reserved linked CxTBR.TSEL"));
        }
        self.reg = regs;
        self.reload = regs[BNDTR] & COUNT;
        Ok(())
    }

    fn transfer(&mut self, bus: &mut Stm32h743Bus, remaining: u32, single: bool) -> Result<u32> {
        let t = self.reg[TCR];
        let len = remaining.min(((t >> 18) & 127) + 1);
        let src = 1 << ((t >> 4) & 3);
        let dst = 1 << ((t >> 6) & 3);
        let si = step(t, t >> 8, "CxTCR.SINC")?;
        let di = step(t >> 2, t >> 10, "CxTCR.DINC")?;
        let packed = t & (1 << 25) != 0;
        // RM0433 Rev 9 §14.5.6. TLEN counts source bytes for padding and truncation.
        let unit = if packed { src.max(dst) } else { src };
        if !len.is_multiple_of(unit) {
            let dest = packed && len.is_multiple_of(src);
            return Err(Error::Fault((1 << 11) | ((dest as u32) << 7)));
        }
        let sb = self.reg[TBR] & (1 << 16) != 0;
        let db = self.reg[TBR] & (1 << 17) != 0;
        let exchange = (self.reg[CR] >> 12) & 7;
        // Coalesce complete buffers only if the full range is ordinary,
        // disjoint memory. Fall back to buffer boundaries for precise faults.
        if src == dst && si == src && di == dst && exchange == 0 {
            let span = if single { len } else { remaining };
            if span.is_multiple_of(unit) && self.copy(bus, span, src, sb, db) {
                return Ok(span);
            }
        }
        for _ in 0..len / unit {
            let mut value = 0u64;
            for pos in (0..unit).step_by(src as usize) {
                value |= bus.mdma_access(self.reg[SAR], src, sb, None)? << (8 * pos);
                self.reg[SAR] = self.reg[SAR].wrapping_add(si);
            }
            if !packed && src != dst {
                match (t >> 26) & 3 {
                    1 if src < dst => {
                        let shift = 64 - 8 * src;
                        value = (((value << shift) as i64) >> shift) as u64;
                    }
                    2 if src < dst => value <<= 8 * (dst - src),
                    2 => value >>= 8 * (src - dst),
                    3 => return Err(Error::Unsupported("CxTCR.PAM")),
                    _ => {}
                }
            }
            let output = if packed { unit } else { dst };
            // Each exchange toggles one byte index bit within the destination element.
            if exchange != 0 {
                let bytes = value.to_le_bytes();
                value = u64::from_le_bytes(std::array::from_fn(|i| {
                    bytes[i ^ (exchange & (dst - 1)) as usize]
                }));
            }
            for pos in (0..output).step_by(dst as usize) {
                bus.mdma_access(self.reg[DAR], dst, db, Some(value >> (8 * pos)))?;
                self.reg[DAR] = self.reg[DAR].wrapping_add(di);
            }
        }
        Ok(len)
    }

    fn copy(&mut self, bus: &mut Stm32h743Bus, n: u32, size: u32, sb: bool, db: bool) -> bool {
        if !bus.ram_checks.is_empty() {
            return false;
        }
        let (s, d) = (self.reg[SAR], self.reg[DAR]);
        let (Some((i, x)), Some((j, y))) = (m::window(s, n), m::window(d, n)) else {
            return false;
        };
        if (size == 8 && (sb || db))
            || ((i == 6 || j == 6) && bus.rtc.sram_locked)
            || i == 0
            || j == 0
            || sb != matches!(i, 1 | 2)
            || db != matches!(j, 1 | 2)
            || !(s | d).is_multiple_of(size)
        {
            return false;
        }
        let len = n as usize;
        if i == j {
            if x.abs_diff(y) < len {
                return false;
            }
            bus.memory[i].copy_within(x..x + len, y);
        } else {
            let [from, to] = bus.memory.get_disjoint_mut([i, j]).unwrap();
            to[y..y + len].copy_from_slice(&from[x..x + len]);
        }
        self.reg[SAR] += n;
        self.reg[DAR] += n;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_impossible_saved_registers() {
        for (reg, value) in [
            (CR, SWRQ),
            (CR, 1 << 9),
            (ISR, 1 << 16),
            (TBR, 1 << 20),
            (BNDTR, 1),
            (ESR, 1),
        ] {
            let mut mdma = Mdma::default();
            mdma.channels[15].reg[reg] = value;
            assert!(!mdma.valid(), "register {reg}");
        }
    }
}

#[test]
fn only_irq_controls_and_transfer_requests_require_resampling() {
    let mut bus = Stm32h743Bus::new(None, false);
    bus.take_line_change();
    bus.sync(mimop::time::Tick(1));
    assert!(!bus.take_line_change());
    for r in [SAR, DAR, TCR, BNDTR, IFCR, CR] {
        bus.write_mdma(64 + 4 * r as u32, 0, !0);
        assert_eq!(bus.take_line_change(), matches!(r, IFCR | CR));
    }
}
