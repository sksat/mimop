//! Armv7-M DWT COMP, MASK and FUNCTION. Nordic PS §4.8 implements four slots.
use super::*;

#[derive(Clone, Copy, Default, Debug, Serialize, Deserialize)]
struct Comparator {
    address: u32,
    mask: u32,
    function: u32,
    #[serde(skip)]
    host: bool,
}
#[derive(Clone, Default, Debug, Serialize, Deserialize)]
pub struct Dwt {
    slots: [Comparator; 4],
    active: bool,
    #[serde(skip)]
    hit: Option<(u32, u32)>,
}
const MATCHED: u32 = 1 << 24;
impl Dwt {
    pub(super) fn clear(&mut self, a: u32) {
        self.slots[((a - 0xe0001020) / 16) as usize].function &= !MATCHED;
    }
    pub(super) fn read(&self, a: u32) -> Option<u32> {
        let slot = self.slots.get(((a - 0xe0001020) / 16) as usize)?;
        Some(match a & 15 {
            0 => slot.address,
            4 => slot.mask,
            8 => slot.function,
            _ => return None,
        })
    }
    pub(super) fn write(&mut self, a: u32, v: u32) -> Result<(), BusError> {
        let slot = &mut self.slots[((a - 0xe0001020) / 16) as usize];
        match a & 15 {
            0 => slot.address = v,
            4 => slot.mask = v & 31,
            8 if matches!(v & 15, 0 | 3..=7)
                && v & 0x320 == 0
                && (v & 128 == 0 || a == 0xe0001028 && v & 15 == 4) =>
            {
                slot.function = v & 0xc8f
            }
            _ => return Err(BusError::Unmapped { address: a }),
        }
        self.refresh();
        Ok(())
    }
    fn refresh(&mut self) {
        self.hit = None;
        self.active = self.slots.iter().any(|s| s.function & 15 != 0);
    }
    pub fn watch(&mut self, a: u32, n: u32, function: u32, add: bool) -> bool {
        if !n.is_power_of_two() || a & (n - 1) != 0 || !(5..=7).contains(&function) {
            return false;
        }
        let mask = n.trailing_zeros();
        let existing = self.slots.iter().position(|s| {
            s.host && s.address == a && s.mask == mask && s.function & 15 == function
        });
        if add {
            if existing.is_some() {
                return true;
            }
            let Some(s) = self.slots.iter_mut().find(|s| s.function & 15 == 0) else {
                return false;
            };
            *s = Comparator {
                address: a,
                mask,
                function,
                host: true,
            };
        } else if let Some(i) = existing {
            self.slots[i] = Comparator::default()
        } else {
            return false;
        }
        self.refresh();
        true
    }
    pub fn hit(&self) -> Option<(u32, u32)> {
        self.hit
    }
    pub fn active(&self) -> bool {
        self.active
    }
}
impl<C: V7mChip> Scs<C> {
    pub fn dwt_begin(&mut self, pc: u32, now: u64) {
        self.dwt.hit = None;
        if self.demcr & (1 << 24) == 0 {
            return;
        }
        let cycle = self.read_at(0xe0001004, now).unwrap();
        for s in &mut self.dwt.slots {
            if s.function & 15 == 4
                && if s.function & 128 != 0 {
                    self.dwt_ctrl & 1 != 0 && cycle == s.address
                } else {
                    (pc ^ s.address) >> s.mask == 0
                }
            {
                s.function |= MATCHED;
                self.dfsr |= 4;
                self.dwt.hit = Some((s.address, 4));
            }
        }
    }
    pub(crate) fn trace_enabled(&self) -> bool {
        self.demcr & (1 << 24) != 0
    }
    pub(crate) fn dwt_data(&mut self, a: u32, write: bool) -> Option<u8> {
        let mut packet = None;
        for (i, s) in self.dwt.slots.iter_mut().enumerate() {
            let f = s.function & 15;
            if f == 3 && self.demcr & (1 << 24) != 0 && (a ^ s.address) >> s.mask == 0 {
                s.function |= MATCHED;
                packet = Some(0x84 | (i as u8) << 4 | u8::from(write) << 3);
            }
            if (s.host || self.demcr & (1 << 24) != 0)
                && (f == 7 || f == 5 + u32::from(write))
                && (a ^ s.address) >> s.mask == 0
            {
                s.function |= MATCHED;
                self.dfsr |= 4;
                self.dwt.hit = Some((s.address, f));
            }
        }
        packet
    }
}
