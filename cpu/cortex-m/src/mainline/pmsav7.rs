//! ARMv7-M unified MPU (DDI 0403E B3.5, PM0253 §4.6).
use core::sync::atomic::{AtomicU32, Ordering};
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

// Each entry is a complete positive result. Relaxed accesses preserve Sync
// without publishing any other data. Writes require exclusive access.
#[derive(Default, Debug)]
struct Permissions([AtomicU32; 3]);

// Derived permissions are neither architectural state nor valid across the
// clone-and-commit transaction in write().
impl Clone for Permissions {
    fn clone(&self) -> Self {
        Self::default()
    }
}
/// Register offsets are relative to MPU_TYPE. Attribute memory types are
/// retained for readback, with coherent memory independent of cache policy.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(bound(
    serialize = "[Region; N]: Serialize",
    deserialize = "[Region; N]: Deserialize<'de>"
))]
pub struct Pmsa<const N: usize> {
    ctrl: u32,
    rnr: u32,
    regions: [Region; N],
    #[serde(skip)]
    permitted: Permissions,
    // RNR cannot change before the next write resolves this check.
    #[serde(skip)]
    pending_alignment: bool,
}
impl<const N: usize> PartialEq for Pmsa<N> {
    fn eq(&self, other: &Self) -> bool {
        self.ctrl == other.ctrl && self.rnr == other.rnr && self.regions == other.regions
    }
}
impl<const N: usize> Eq for Pmsa<N> {}
impl<const N: usize> Default for Pmsa<N> {
    fn default() -> Self {
        assert!((1..=16).contains(&N));
        Self {
            ctrl: 0,
            rnr: 0,
            regions: [Region::default(); N],
            permitted: Permissions::default(),
            pending_alignment: false,
        }
    }
}
impl<const N: usize> Pmsa<N> {
    /// ENABLE is the cached decision for dispatch, independent of region contents.
    pub fn enabled(&self) -> bool {
        self.ctrl & 1 != 0
    }
    pub fn read(&self, offset: u32) -> u32 {
        let r = self.regions[self.rnr as usize];
        match offset {
            0 => (N as u32) << 8,
            4 => self.ctrl,
            8 => self.rnr,
            12 | 20 | 28 | 36 => r.base | self.rnr,
            16 | 24 | 32 | 40 => r.attr,
            _ => 0,
        }
    }
    #[inline]
    pub fn alignment_pending(&self) -> bool {
        self.pending_alignment
    }
    pub fn take_pending_alignment(&mut self) -> Option<(String, String)> {
        if !core::mem::take(&mut self.pending_alignment) {
            return None;
        }
        let i = self.rnr as usize;
        let r = self.regions[i];
        (self.enabled() && r.attr & 1 != 0 && r.misaligned()).then(|| r.alignment_violation(i))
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
        let mut next = self.clone();
        let mut violations = Vec::new();
        let pending = next.pending_alignment;
        if matches!(offset, 16 | 24 | 32 | 40)
            || (matches!(offset, 12 | 20 | 28 | 36) && (value & 16 == 0 || value & 15 == self.rnr))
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
                next.regions[self.rnr as usize].attr = value & ATTR;
                true
            }
            _ => false,
        };
        if commit {
            next.validate_with(|i, r| {
                // CTRL also validates every region, including the deferred one.
                if !(pending && offset == 4 && i == self.rnr as usize) && r.misaligned() {
                    violations.push(r.alignment_violation(i));
                }
            })?;
        }
        *self = next;
        Ok(violations)
    }
    pub fn validate(&self) -> Result<(), &'static str> {
        self.validate_with(|_, _| {})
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
    pub fn permits(
        &self,
        address: u32,
        size: u32,
        access: Access,
        privileged: bool,
        negative_priority: bool,
    ) -> bool {
        let Some(last) = size.checked_sub(1).and_then(|n| address.checked_add(n)) else {
            return false;
        };
        // Every region, SRD and default-map boundary is 32-byte aligned.
        // Low bits distinguish privilege, exception priority and an empty slot.
        let entry = &self.permitted.0[access as usize];
        let key = (address & !31) | 4 | u32::from(privileged) | (u32::from(negative_priority) << 1);
        if last <= (address | 31) && entry.load(Ordering::Relaxed) == key {
            return true;
        }
        let active = self.enabled() && (!negative_priority || self.ctrl & 2 != 0);
        // The smallest region and smallest usable subregion are both 32 bytes.
        let mut a = address;
        loop {
            // DDI 0403E B3.5.1 and B3.1 Table B3-1: System is always XN.
            // Peripheral and Device inherit XN only on the default map.
            let execute = access == Access::Execute;
            if execute && a >= 0xe000_0000 {
                return false;
            }
            let use_mpu = active && !(0xe000_0000..0xe010_0000).contains(&a);
            if use_mpu && let Some(r) = self.regions.iter().rev().find(|r| r.hit(a)) {
                if !r.allows(access, privileged) {
                    return false;
                }
            } else if (use_mpu && (!privileged || self.ctrl & 4 == 0))
                || (execute && default_map_xn(a))
            {
                return false;
            }
            if (a | 31) >= last {
                entry.store(key, Ordering::Relaxed);
                return true;
            }
            a = (a | 31) + 1;
        }
    }
}
/// DDI 0403E Table B3-1, Peripheral, Device and System.
pub fn default_map_xn(a: u32) -> bool {
    (0x4000_0000..0x6000_0000).contains(&a) || a >= 0xa000_0000
}

#[test]
fn restored_registers_must_be_representable() {
    let mut m = Pmsa::<16> {
        rnr: 16,
        ..Default::default()
    };
    assert!(m.validate().is_err());
    m.rnr = 0;
    m.regions[15].attr = 1 << 31;
    assert!(m.validate().is_err());
    m.regions[15].attr = 1;
    assert!(m.validate().is_ok());
    assert!(m.write(4, 1).is_err());
    assert!(!m.enabled());
    m.ctrl = 1;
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
