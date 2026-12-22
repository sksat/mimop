//! ARMv7-M unified MPU (DDI 0403E B3.5, PM0253 §4.6).
use core::sync::atomic::{AtomicU64, Ordering};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Read,
    Write,
    Execute,
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Region {
    base: u32,
    attr: u32,
}

const ATTR: u32 = 0x173f_ff3f;
impl Region {
    fn size(self) -> u64 {
        2u64 << ((self.attr >> 1) & 31)
    }
    fn misaligned(self) -> bool {
        u64::from(self.base) & (self.size() - 1) != 0
    }
    fn alignment_violation(self, i: usize) -> (String, String) {
        (
            "MPU region base not aligned to SIZE".to_owned(),
            format!(
                "region {i} base {:#010x}, SIZE {} B",
                self.base,
                self.size()
            ),
        )
    }
    fn validate(self) -> Result<(), &'static str> {
        if self.size() < 32 {
            return Err("unsupported MPU SIZE below 32 bytes");
        }
        if self.attr >> 24 & 7 == 4 {
            return Err("unsupported MPU AP=100");
        }
        Ok(())
    }
    fn hit(self, a: u32) -> bool {
        if self.attr & 1 == 0 {
            return false;
        }
        let size = self.size();
        // DDI 0403E B3.5.9 / PM0253 §4.6.5 require size alignment.
        // Deterministically ignore low ADDR bits for matching, retaining RBAR for readback.
        let base = u64::from(self.base) & !(size - 1);
        let offset = u64::from(a).wrapping_sub(base);
        offset < size && (size < 256 || self.attr & (1 << (8 + offset * 8 / size)) == 0)
    }
    fn allows(self, access: Access, p: bool) -> bool {
        if access == Access::Execute && self.attr & (1 << 28) != 0 {
            return false;
        }
        let read = access != Access::Write;
        match self.attr >> 24 & 7 {
            1 => p,
            2 => p || read,
            3 => true,
            5 => p && read,
            6 | 7 => read,
            _ => false,
        }
    }
}

const SYSTEM: u32 = 0xe000_0000;
const PPB_END: u32 = 0xe010_0000;
const LIMIT: u64 = 1 << 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Window {
    lo: u32,
    len: u32,
}

impl Window {
    fn pack(self) -> u64 {
        u64::from(self.lo) | (u64::from(self.len) << 32)
    }
    fn unpack(bits: u64) -> Self {
        Self {
            lo: bits as u32,
            len: (bits >> 32) as u32,
        }
    }
    fn covers(self, address: u32, size: u32) -> bool {
        let offset = address.wrapping_sub(self.lo);
        offset < self.len && size <= self.len - offset
    }
}

// Each entry is a complete positive result. Relaxed accesses preserve Sync
// without publishing any other data. Writes require exclusive access.
#[derive(Default, Debug)]
struct Permissions([[[AtomicU64; 8]; 2]; 3]);

// Derived from the registers, not architectural state: a clone starts cold.
impl Clone for Permissions {
    #[inline]
    fn clone(&self) -> Self {
        Self::default()
    }
}

/// Separate from Pmsa so write transactions never copy the derived permission cache.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(
    rename = "Pmsa",
    bound(
        serialize = "[Region; N]: Serialize",
        deserialize = "[Region; N]: Deserialize<'de>"
    )
)]
struct Registers<const N: usize> {
    ctrl: u32,
    rnr: u32,
    regions: [Region; N],
    // RNR cannot change before the next write resolves this check.
    #[serde(skip)]
    pending_alignment: bool,
}
impl<const N: usize> PartialEq for Registers<N> {
    fn eq(&self, other: &Self) -> bool {
        self.ctrl == other.ctrl && self.rnr == other.rnr && self.regions == other.regions
    }
}
impl<const N: usize> Eq for Registers<N> {}
impl<const N: usize> Registers<N> {
    fn enabled(&self) -> bool {
        self.ctrl & 1 != 0
    }
    fn take_pending_alignment(&mut self) -> Option<(String, String)> {
        if !core::mem::take(&mut self.pending_alignment) {
            return None;
        }
        let i = self.rnr as usize;
        let r = self.regions[i];
        (self.enabled() && r.attr & 1 != 0 && r.misaligned()).then(|| r.alignment_violation(i))
    }
    fn validate_with(
        &self,
        mut enabled_region: impl FnMut(usize, Region),
    ) -> Result<(), &'static str> {
        if self.rnr as usize >= N {
            return Err("unsupported MPU RNR");
        }
        if self.ctrl & !7 != 0 || self.ctrl & 3 == 2 {
            return Err("unsupported MPU CTRL (HFNMIENA requires ENABLE)");
        }
        for (i, r) in self.regions.into_iter().enumerate() {
            if r.base & 31 != 0 || r.attr & !ATTR != 0 {
                return Err("invalid MPU reserved bits");
            }
            if self.enabled() && r.attr & 1 != 0 {
                r.validate()?;
                enabled_region(i, r);
            }
        }
        Ok(())
    }
}
/// Register offsets are relative to MPU_TYPE. Attribute memory types are
/// retained for readback, with coherent memory independent of cache policy.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(
    transparent,
    bound(
        serialize = "Registers<N>: Serialize",
        deserialize = "Registers<N>: Deserialize<'de>"
    )
)]
pub struct Pmsa<const N: usize> {
    regs: Registers<N>,
    #[serde(skip)]
    permitted: Permissions,
}
impl<const N: usize> PartialEq for Pmsa<N> {
    fn eq(&self, other: &Self) -> bool {
        self.regs == other.regs
    }
}
impl<const N: usize> Eq for Pmsa<N> {}
impl<const N: usize> Default for Pmsa<N> {
    fn default() -> Self {
        assert!((1..=16).contains(&N));
        Self {
            regs: Registers {
                ctrl: 0,
                rnr: 0,
                regions: [Region::default(); N],
                pending_alignment: false,
            },
            permitted: Permissions::default(),
        }
    }
}
impl<const N: usize> Pmsa<N> {
    /// ENABLE is the cached decision for dispatch, independent of region contents.
    pub fn enabled(&self) -> bool {
        self.regs.enabled()
    }
    pub fn read(&self, offset: u32) -> u32 {
        let r = self.regs.regions[self.regs.rnr as usize];
        match offset {
            0 => (N as u32) << 8,
            4 => self.regs.ctrl,
            8 => self.regs.rnr,
            12 | 20 | 28 | 36 => r.base | self.regs.rnr,
            16 | 24 | 32 | 40 => r.attr,
            _ => 0,
        }
    }
    #[inline]
    pub fn alignment_pending(&self) -> bool {
        self.regs.pending_alignment
    }
    pub fn take_pending_alignment(&mut self) -> Option<(String, String)> {
        self.regs.take_pending_alignment()
    }
    /// CMSIS can replace an enabled region with an STM of RBAR then RASR.
    /// Defer RBAR misalignment until the next MPU write or exception boundary.
    /// An immediately following RASR commits only the replacement configuration.
    /// DDI 0403E B3.5 leaves selectors >= DREGION UNPREDICTABLE.
    /// Reject RNR and valid RBAR.REGION atomically so the SoC can halt
    /// at the offending store without aliasing another region.
    pub fn write(
        &mut self,
        offset: u32,
        value: u32,
    ) -> Result<Vec<(String, String)>, &'static str> {
        let mut next = self.regs.clone();
        let mut violations = Vec::new();
        let pending = next.pending_alignment;
        if matches!(offset, 16 | 24 | 32 | 40)
            || (matches!(offset, 12 | 20 | 28 | 36)
                && (value & 16 == 0 || value & 15 == self.regs.rnr))
        {
            next.pending_alignment = false;
        } else {
            violations.extend(next.take_pending_alignment());
        }
        let commit = match offset {
            4 => {
                next.ctrl = value & 7;
                true
            }
            8 => {
                next.rnr = value & 255;
                if next.rnr as usize >= N {
                    return Err("unsupported MPU RNR");
                }
                false
            }
            12 | 20 | 28 | 36 => {
                if value & 16 != 0 {
                    next.rnr = value & 15;
                }
                let r = next
                    .regions
                    .get_mut(next.rnr as usize)
                    .ok_or("unsupported MPU RBAR.REGION")?;
                r.base = value & !31;
                next.pending_alignment = self.enabled() && r.attr & 1 != 0 && r.misaligned();
                false
            }
            16 | 24 | 32 | 40 => {
                next.regions[self.regs.rnr as usize].attr = value & ATTR;
                true
            }
            _ => false,
        };
        if commit {
            next.validate_with(|i, r| {
                // CTRL also validates every region, including the deferred one.
                if !(pending && offset == 4 && i == self.regs.rnr as usize) && r.misaligned() {
                    violations.push(r.alignment_violation(i));
                }
            })?;
        }
        self.regs = next;
        self.permitted = Permissions::default();
        Ok(violations)
    }
    pub fn validate(&self) -> Result<(), &'static str> {
        self.regs.validate_with(|_, _| {})
    }
    #[inline]
    pub fn permits(
        &self,
        address: u32,
        size: u32,
        access: Access,
        privileged: bool,
        negative_priority: bool,
    ) -> bool {
        if size == 0 {
            return false;
        }
        if !self.enabled() || (negative_priority && self.regs.ctrl & 2 == 0) {
            return if access == Access::Execute {
                default_execute_window(address).is_some_and(|w| w.covers(address, size))
            } else {
                address.checked_add(size - 1).is_some()
            };
        }
        let slot =
            &self.permitted.0[access as usize][privileged as usize][(address >> 29) as usize];
        if Window::unpack(slot.load(Ordering::Relaxed)).covers(address, size) {
            debug_assert!(
                self.window(address, access, privileged)
                    .is_some_and(|w| w.covers(address, size))
            );
            return true;
        }
        self.miss(address, size, access, privileged, slot)
    }

    #[inline(never)]
    fn miss(
        &self,
        mut address: u32,
        size: u32,
        access: Access,
        privileged: bool,
        slot: &AtomicU64,
    ) -> bool {
        let end = u64::from(address) + u64::from(size);
        if end > LIMIT {
            return false;
        }
        let start = address;
        loop {
            let Some(w) = self.window(address, access, privileged) else {
                return false;
            };
            let next = u64::from(w.lo) + u64::from(w.len);
            if next >= end {
                if start == address {
                    slot.store(w.pack(), Ordering::Relaxed);
                }
                return true;
            }
            address = next as u32;
        }
    }

    /// Active MPU only. PPB bypasses regions and bounds every window,
    /// so even a 4 GiB region yields a representable length.
    fn window(&self, address: u32, access: Access, p: bool) -> Option<Window> {
        let execute = access == Access::Execute;
        if execute && address >= SYSTEM {
            return None;
        }
        let a = u64::from(address);
        let (mut lo, mut hi) = if address < SYSTEM {
            (0, u64::from(SYSTEM))
        } else if address < PPB_END {
            return Some(Window {
                lo: SYSTEM,
                len: PPB_END - SYSTEM,
            });
        } else {
            (u64::from(PPB_END), LIMIT)
        };
        for r in self.regs.regions.iter().rev() {
            if r.attr & 1 == 0 {
                continue;
            }
            let size = r.size();
            let base = u64::from(r.base) & !(size - 1);
            // Each enabled run can shadow a lower-priority grant, even
            // when its first enabled subregion lies above the query.
            let (step, mut mask) = if size < 256 {
                (size, 1u32)
            } else {
                (size / 8, !(r.attr >> 8) & 255)
            };
            while mask != 0 {
                let first = mask.trailing_zeros();
                let after = first + (mask >> first).trailing_ones();
                let start = base + step * u64::from(first);
                let end = base + step * u64::from(after);
                if a < start {
                    hi = hi.min(start);
                    break;
                }
                if a < end {
                    debug_assert!(r.hit(address));
                    return r.allows(access, p).then_some(Window {
                        lo: lo.max(start) as u32,
                        len: (hi.min(end) - lo.max(start)) as u32,
                    });
                }
                lo = lo.max(end);
                mask &= u32::MAX << after;
            }
            debug_assert!(!r.hit(address));
        }
        if !p || self.regs.ctrl & 4 == 0 {
            return None;
        }
        if execute {
            let w = default_execute_window(address)?;
            lo = lo.max(u64::from(w.lo));
            hi = hi.min(u64::from(w.lo + w.len));
        }
        Some(Window {
            lo: lo as u32,
            len: (hi - lo) as u32,
        })
    }
}
/// DDI 0403E Table B3-1, Peripheral, Device and System.
pub fn default_map_xn(a: u32) -> bool {
    default_execute_window(a).is_none()
}

fn default_execute_window(a: u32) -> Option<Window> {
    match a {
        0..0x4000_0000 => Some(Window {
            lo: 0,
            len: 0x4000_0000,
        }),
        0x6000_0000..0xa000_0000 => Some(Window {
            lo: 0x6000_0000,
            len: 0x4000_0000,
        }),
        _ => None,
    }
}

#[test]
fn restored_registers_must_be_representable() {
    let mut m = Pmsa::<16>::default();
    m.regs.rnr = 16;
    assert!(m.validate().is_err());
    m.regs.rnr = 0;
    m.regs.regions[15].attr = 1 << 31;
    assert!(m.validate().is_err());
    m.regs.regions[15].attr = 1;
    assert!(m.validate().is_ok());
    assert!(m.write(4, 1).is_err());
    assert!(!m.enabled());
    m.regs.ctrl = 1;
    assert!(m.validate().is_err());
}

#[test]
fn size_masks_base_only_for_matching() {
    let mut m = Pmsa::<16>::default();
    m.write(12, 0x48021800).unwrap();
    m.write(16, 0x13010017).unwrap();
    m.write(4, 1).unwrap();
    assert_eq!(m.read(12), 0x48021800);
    for a in [0x48021000, 0x48021fff] {
        assert!(m.permits(a, 1, Access::Write, false, false));
    }
    for a in [0x48020fff, 0x48022000, 0x480227ff] {
        assert!(!m.permits(a, 1, Access::Write, false, false));
    }
}

#[cfg(test)]
mod windows {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn top_slot() {
        let w = Window {
            lo: PPB_END,
            len: (LIMIT - u64::from(PPB_END)) as u32,
        };
        let slot = AtomicU64::new(w.pack());
        let cached = Window::unpack(slot.load(Ordering::Relaxed));
        assert_eq!(cached, w);
        assert!(cached.covers(u32::MAX, 1));
        assert!(!cached.covers(u32::MAX, 2));
        assert!(!cached.covers(0, 1));
        assert!(!Window::unpack(0).covers(0, 1));
    }

    proptest! {
        #[test]
        fn allowed_throughout_window(raw in any::<[(u32,u32);8]>(), address in any::<u32>(), background in any::<bool>()) {
            check_window(raw,address,background);
        }
    }

    fn check_window(raw: [(u32, u32); 8], address: u32, background: bool) {
        let mut m = Pmsa::<8>::default();
        m.regs.ctrl = if background { 5 } else { 1 };
        let mut edges = vec![
            0,
            0x4000_0000,
            0x6000_0000,
            0xa000_0000,
            u64::from(SYSTEM),
            u64::from(PPB_END),
            LIMIT,
        ];
        for (r, (base, attr)) in m.regs.regions.iter_mut().zip(raw) {
            r.base = base & !31;
            r.attr = attr & ATTR;
            if r.size() < 32 {
                r.attr |= 8;
            }
            if r.attr >> 24 & 7 == 4 {
                r.attr |= 1 << 24;
            }
            let start = u64::from(r.base) & !(r.size() - 1);
            let parts = if r.size() < 256 { 1 } else { 8 };
            edges.extend((0..=parts).map(|i| start + i * r.size() / parts));
        }
        for p in [false, true] {
            for access in [Access::Read, Access::Write, Access::Execute] {
                let allowed = |a| {
                    if access == Access::Execute && a >= SYSTEM {
                        return false;
                    }
                    if (SYSTEM..PPB_END).contains(&a) {
                        return true;
                    }
                    match m.regs.regions.iter().rev().find(|r| r.hit(a)) {
                        Some(r) => r.allows(access, p),
                        None => {
                            p && background && (access != Access::Execute || !default_map_xn(a))
                        }
                    }
                };
                let window = m.window(address, access, p);
                assert_eq!(window.is_some(), allowed(address));
                if let Some(w) = window {
                    let lo = u64::from(w.lo);
                    let end = lo + u64::from(w.len);
                    assert!(end <= LIMIT && (lo..end).contains(&u64::from(address)));
                    for a in [lo, end - 1, (lo + end) / 2, lo + u64::from(w.len) / 3] {
                        assert!(allowed(a as u32));
                    }
                    for &edge in &edges {
                        for a in [edge.saturating_sub(1), edge] {
                            if (lo..end).contains(&a) {
                                assert!(allowed(a as u32));
                            }
                        }
                    }
                }
            }
        }
    }
}
