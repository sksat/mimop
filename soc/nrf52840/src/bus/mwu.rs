use super::*;
use crate::ip::Events;
const MASK: u32 = 0x0f0000ff;
#[derive(Default, Serialize, Deserialize)]
pub(super) struct Watch {
    pub enabled: u32,
    pub events: Events,
    nmi: u32,
    regions: [[u32; 2]; 4],
    subs: [u32; 2],
    status: [u32; 4],
    pending: std::collections::VecDeque<(u64, u32, [u32; 4])>,
}
impl Watch {
    pub fn due(&self) -> Option<u64> {
        self.pending.front().map(|p| p.0)
    }
    pub fn nmi(&self) -> bool {
        self.events.flags & self.nmi != 0
    }
    pub fn access(&mut self, o: u32, w: Option<u32>) -> Option<u32> {
        match o {
            0x100..=0x11c | 0x160..=0x16c => self.events.access(o, Some((o - 0x100) / 4), w),
            0x300..=0x308 | 0x320..=0x328 | 0x510..=0x518 => {
                let r = match o & !15 {
                    0x300 => &mut self.events.enabled,
                    0x320 => &mut self.nmi,
                    _ => &mut self.enabled,
                };
                if let Some(v) = w {
                    *r = match o & 15 {
                        0 => v,
                        4 => *r | v,
                        _ => *r & !v,
                    } & MASK;
                }
                Some(*r)
            }
            0x400..=0x40c => {
                let r = &mut self.status[((o - 0x400) / 4) as usize];
                *r &= !w.unwrap_or(0);
                Some(*r)
            }
            0x600..=0x634 if o & 8 == 0 => register(
                &mut self.regions[((o - 0x600) / 16) as usize][((o & 4) / 4) as usize],
                w,
                !0,
            ),
            0x6c8 | 0x6d8 => register(&mut self.subs[usize::from(o == 0x6d8)], w, !0),
            _ => None,
        }
    }
}
impl Bus {
    #[inline]
    pub(crate) fn watching(&self) -> bool {
        self.mwu.enabled != 0
    }
    pub(crate) fn watch_nmi(&self) -> bool {
        self.mwu.nmi()
    }
    #[cold]
    pub(super) fn watch_access(&mut self, a: u32, len: u32, read: bool) {
        if self.debug_access || !matches!(a,0x20000000..=0x2003ffff|0x40000000..=0x5fffffff) {
            return;
        }
        let m = &mut self.mwu;
        let mut flags = 0;
        for (i, &[start, end]) in m.regions.iter().enumerate() {
            if a <= end && a + len > start && start <= end {
                flags |= 1 << (2 * i + usize::from(read));
            }
        }
        let mut status = [0; 4];
        if (0x40000000..0x40040000).contains(&a) {
            let i = ((a >> 17) & 1) as usize;
            let bit = 1 << ((a >> 12) & 31);
            let j = 2 * i + usize::from(read);
            if m.subs[i] & bit != 0 && m.enabled & (1 << (24 + j)) != 0 {
                flags |= 1 << (24 + j);
                status[j] = bit;
            }
        }
        flags &= m.enabled;
        if flags != 0 {
            m.pending
                .push_back((self.now.saturating_add(2), flags, status));
            self.schedule();
        }
    }
    pub(super) fn watch_advance(&mut self) {
        while self.mwu.due() == Some(self.now) {
            let (_, flags, status) = self.mwu.pending.pop_front().unwrap();
            self.mwu.events.flags |= flags;
            for (r, bits) in self.mwu.status.iter_mut().zip(status) {
                *r |= bits
            }
            events::emit(&mut self.events, 0x40020100, flags);
        }
        self.schedule();
    }
}
