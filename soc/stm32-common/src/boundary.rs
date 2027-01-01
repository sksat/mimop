//! Derived state for MMIO boundaries. None of these caches belongs in saved state.
use mimop::time::Tick;
use std::cell::Cell;

pub fn earliest(a: Option<Tick>, b: Option<Tick>) -> Option<Tick> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, None) => a,
        (None, b) => b,
    }
}

/// Visit changed instances in hardware table order.
pub fn indices(mut bits: u32) -> impl Iterator<Item = usize> {
    std::iter::from_fn(move || {
        if bits == 0 {
            return None;
        }
        let i = bits.trailing_zeros() as usize;
        bits &= bits - 1;
        Some(i)
    })
}

/// Reassert held lines without consulting peripherals that have not changed.
pub fn sample_lines(
    irqs: &[usize],
    dirty: u16,
    mut active: u16,
    read: impl Fn(usize) -> bool,
    mut set: impl FnMut(usize, bool),
) -> u16 {
    for i in indices((dirty | active).into()) {
        let bit = 1 << i;
        let high = dirty & bit == 0 || read(i);
        set(irqs[i], high);
        active = (active & !bit) | ((high as u16) << i);
    }
    active
}

/// Cache absolute deadlines independently so a register access only queries its owner.
#[derive(Clone, Debug)]
pub struct Deadlines<const N: usize> {
    entries: [Cell<Option<Tick>>; N],
    dirty: Cell<u16>,
    scheduled: Cell<u16>,
    next: Cell<Option<Tick>>,
}
impl<const N: usize> Default for Deadlines<N> {
    fn default() -> Self {
        Self {
            entries: std::array::from_fn(|_| Cell::new(None)),
            dirty: Cell::new(Self::ALL),
            scheduled: Cell::new(0),
            next: Cell::new(None),
        }
    }
}
impl<const N: usize> Deadlines<N> {
    const ALL: u16 = u16::MAX >> (16 - N);
    pub fn invalidate(&self, mask: u16) {
        self.dirty.set(self.dirty.get() | mask);
    }
    pub fn invalidate_all(&self) {
        self.dirty.set(Self::ALL);
    }
    pub fn refresh(&self, read: impl Fn(usize) -> Option<Tick>) -> bool {
        let dirty = self.dirty.replace(0);
        if dirty == 0 {
            return false;
        }
        for i in indices(dirty.into()) {
            self.update(i, read(i));
        }
        true
    }
    /// Ports report their new deadline as part of the access itself.
    pub fn update(&self, index: usize, due: Option<Tick>) {
        let old = self.entries[index].replace(due);
        if old == due {
            return;
        }
        let others = self.scheduled.get() & !(1 << index);
        self.scheduled
            .set(others | (u16::from(due.is_some()) << index));
        if others == 0 {
            self.next.set(due);
            return;
        }
        let min = self.next.get();
        self.next.set(if old.is_some() && old == min {
            indices(others.into())
                .filter_map(|i| self.entries[i].get())
                .fold(due, |n, t| earliest(n, Some(t)))
        } else {
            earliest(min, due)
        });
    }
    /// A batch can span several distinct deadlines.
    pub fn scheduled_mask(&self) -> u16 {
        self.scheduled.get()
    }
    /// Instances sharing the earliest deadline. A single active timer needs no scan.
    pub fn due_mask(&self) -> u16 {
        let mask = self.scheduled.get();
        if mask & mask.wrapping_sub(1) == 0 {
            return mask;
        }
        indices(mask.into()).fold(0, |m, i| {
            m | (u16::from(self.entries[i].get() == self.next.get()) << i)
        })
    }
    pub fn next(&self) -> Option<Tick> {
        self.next.get()
    }
    pub fn at(&self, i: usize) -> Option<Tick> {
        self.entries[i].get()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timer_deadlines_include_ties_and_drop_cancelled_events() {
        let d = Deadlines::<14>::default();
        d.refresh(|i| match i {
            0 | 13 => Some(Tick(5)),
            4 => Some(Tick(12)),
            _ => None,
        });
        assert_eq!(d.due_mask(), 0x2001);
        d.update(0, Some(Tick(7)));
        assert_eq!(d.due_mask(), 0x2000);
        d.update(13, None);
        assert_eq!(d.next(), Some(Tick(7)));
        d.update(0, None);
        assert_eq!(d.due_mask(), 16);
        d.update(4, None);
        assert_eq!(d.next(), None);
        assert_eq!(d.due_mask(), 0);
    }
}
