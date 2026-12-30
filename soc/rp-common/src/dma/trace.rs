//! RP2040 §2.5.2–3. Partial evaluation of uncontested sleeping grants.
use super::*;
use crate::bus::SimpleBus;

const SLOTS: usize = 1024;
const MAX_GRANTS: u8 = 24;

#[derive(Default, Clone, Copy)]
struct Change {
    channel: u8,
    ctrl: u32,
    before: [u32; 4],
    after: [u32; 4],
}
fn words(c: &DmaChannel) -> [u32; 4] {
    [c.read_addr, c.write_addr, c.trans_count_reload, c.remaining]
}

#[derive(Default)]
struct Trace {
    changes: [Change; 6],
    controls: [(u32, u32); MAX_GRANTS as usize],
    checks: u8,
    count: u8,
    grants: u8,
    busy: u32,
    waiting: u32,
    special: u32,
    exit_busy: u32,
    raised: u32,
    writer: u8,
    high: u8,
    low: u8,
}

impl Trace {
    // Run the existing word interpreter on a private controller. Only
    // assignments still visible on exit need to be materialised.
    fn record(d: &DmaController, bus: &SimpleBus, waiting: u32, limit: u8) -> Option<Self> {
        let mut next = d.clone();
        next.intr = 0;
        // Uncontested grants cannot read the priority cursors. A sentinel
        // distinguishes a cursor assignment from an untouched live value.
        next.effects.high_next = u8::MAX;
        next.effects.low_next = u8::MAX;
        let mut touched = 0u32;
        let mut t = Self {
            busy: d.busy_mask,
            waiting,
            special: d.effects.special & waiting,
            ..Default::default()
        };
        while t.grants < limit {
            let Some((i, src, dst)) = next.uncontested_word(waiting) else {
                break;
            };
            let off = dst.wrapping_sub(0x50000000);
            if (src | dst) & 3 != 0
                || !(bus.xip().contains(src) || bus.sram().contains(src))
                || off >= 0x300
                || next.channels[i].ctrl & (1 << 23) != 0
            {
                break;
            }
            let target = (off / CH_STRIDE) as usize;
            let Some(value) = bus.read32_memory(src) else {
                break;
            };
            // §2.5.2. A completing grant also observes the chain target,
            // even when that channel is disabled or already running.
            let ch = &next.channels[i];
            let chain = usize::from(ch.decoded.chain_to);
            if ch.remaining == 1 && chain < NUM_CHANNELS {
                touched |= 1 << chain;
            }
            if bus.sram().contains(src) {
                t.controls[t.checks as usize] = (src, value);
                t.checks += 1;
            }
            let v = next.retire_sleeping(i, value);
            let mut blocked = waiting;

            next.write_sleeping(dst, v, &mut blocked, Tick(0));
            if blocked != waiting
                || next.channels[target].ctrl != d.channels[target].ctrl
                || next.channels[target].error_bits != d.channels[target].error_bits
                || next.has_pending_settle()
            {
                return None;
            }
            touched |= (1 << i) | (1 << target);
            t.grants += 1;
        }
        if t.grants < 2 {
            return None;
        }
        while touched != 0 {
            let i = touched.trailing_zeros() as usize;
            touched &= touched - 1;
            let c = &d.channels[i];
            if c.mode != 0
                || c.credit != 0
                || c.error_bits != 0
                || c.busy != (d.busy_mask & (1 << i) != 0)
            {
                return None;
            }
            *t.changes.get_mut(t.count as usize)? = Change {
                channel: i as u8,
                ctrl: d.channels[i].ctrl,
                before: words(&d.channels[i]),
                after: words(&next.channels[i]),
            };
            t.count += 1;
        }
        t.raised = next.intr;
        t.writer = next.last_writer?;
        t.exit_busy = next.busy_mask;
        t.high = next.effects.high_next;
        t.low = next.effects.low_next;
        Some(t)
    }
    #[inline]
    fn matches(&self, d: &DmaController, waiting: u32) -> bool {
        self.busy == d.busy_mask
            && self.waiting == waiting
            && self.special == d.effects.special & waiting
            && !d.has_pending_settle()
            && d.abort_retiring == 0
            && (d.intr | self.raised) & (d.inte0 | d.inte1) == 0
            && d.intf0 | d.intf1 == 0
            && self.changes[..self.count as usize].iter().all(|change| {
                let c = &d.channels[change.channel as usize];
                c.ctrl == change.ctrl
                    && words(c) == change.before
                    && c.credit == 0
                    && c.mode == 0
                    && c.error_bits == 0
                    && c.busy == (self.busy & (1 << change.channel) != 0)
            })
    }

    #[inline]
    fn install(&self, d: &mut DmaController) {
        for change in &self.changes[..self.count as usize] {
            let c = &mut d.channels[change.channel as usize];
            [c.read_addr, c.write_addr, c.trans_count_reload, c.remaining] = change.after;
            c.busy = self.exit_busy & (1 << change.channel) != 0;
        }
        d.busy_mask = self.exit_busy;
        d.intr |= self.raised;
        d.last_writer = Some(self.writer);
        if self.high != u8::MAX {
            d.effects.high_next = self.high;
        }
        if self.low != u8::MAX {
            d.effects.low_next = self.low;
        }
    }
}

#[derive(Default)]
struct Slot {
    tag: u32,
    heat: u8,
    trace: Trace,
}

/// Keep with the bus. Discard on any XIP change, clone or restore.
#[derive(Default)]
pub struct Cache(Box<[Slot]>);

impl Clone for Cache {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl Cache {
    /// Try one trace inside a sleeping window with stable external requests.
    pub fn replay(
        &mut self,
        d: &mut DmaController,
        bus: &SimpleBus,
        waiting: u32,
        limit: u64,
    ) -> u64 {
        let Some((_, src, dst)) = d.uncontested_word(waiting) else {
            return 0;
        };
        if limit < 2 || !(bus.xip().contains(src) || bus.sram().contains(src)) {
            return 0;
        }
        if self.0.is_empty() {
            self.0 = (0..SLOTS).map(|_| Slot::default()).collect();
        }
        let tag = (src ^ dst.rotate_left(16)).wrapping_mul(0x9e3779b9);
        let slot = &mut self.0[tag as usize >> 22];
        if slot.tag != tag || slot.heat == 0 {
            slot.tag = tag;
            slot.heat = 1;
            return 0;
        }
        if slot.heat == 1 {
            slot.heat = 2;
            slot.trace = Trace::record(d, bus, waiting, limit.min(MAX_GRANTS.into()) as u8)
                .unwrap_or_default();
        }
        let t = &slot.trace;
        if t.grants != 0
            && u64::from(t.grants) <= limit
            && t.matches(d, waiting)
            && t.controls[..t.checks as usize]
                .iter()
                .all(|&(src, v)| bus.sram().read32(src) == Some(v))
        {
            t.install(d);
            return t.grants.into();
        }
        0
    }
}

const _: () = assert!(SLOTS * size_of::<Slot>() <= 1024 * 1024);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bus::MemoryMap;

    #[test]
    fn plain_words() {
        let mut bus = SimpleBus::with_map(&MemoryMap {
            rom_base: 0,
            rom_size: 0,
            xip_base: 0x10000000,
            xip_size: 32,
            sram_base: 0x20000000,
            sram_size: 64,
        });
        bus.xip_mut().load(0x10000000, &[1, 2, 3, 4, 5, 6, 7, 8]);
        let mut d = DmaController::new();
        for (o, v) in [
            (0, 0x10000000),
            (4, 0x50000040),
            (8, 3),
            (12, 57 | (63 << 15)),
        ] {
            d.write_reg(o, v, WriteKind::Normal);
        }
        let mut expected = d.clone();
        for i in 0..2 {
            let v = bus.read32_memory(0x10000000 + 4 * i).unwrap();
            expected.retire_sleeping(0, v);
            expected.write_sleeping(0x50000040 + 4 * i, v, &mut 0, Tick(i.into()));
        }
        let trace = Trace::record(&d, &bus, 0, 2).unwrap();
        let mut wrong = d.clone();
        wrong.write_reg(8, 1, WriteKind::Normal);
        assert!(!trace.matches(&wrong, 0));
        assert!(!trace.matches(&d, 1));
        assert!(trace.matches(&d, 0));
        trace.install(&mut d);
        assert_eq!(
            postcard::to_allocvec(&d).unwrap(),
            postcard::to_allocvec(&expected).unwrap()
        );
    }

    #[test]
    fn ram_control_guard() {
        let mut bus = SimpleBus::with_map(&MemoryMap {
            rom_base: 0,
            rom_size: 0,
            xip_base: 0x10000000,
            xip_size: 32,
            sram_base: 0x20000000,
            sram_size: 64,
        });
        let mut initial = DmaController::new();
        let flags = 9 | (63 << 15);
        for (o, v) in [
            (0, 0x20000000),
            (4, 0x50000078),
            (8, 2),
            (12, flags | 48),
            (80, flags | (1 << 11)),
        ] {
            initial.write_reg(o, v, WriteKind::Normal);
        }
        bus.sram_mut().write32(0x20000000, 3);
        bus.sram_mut().write32(0x20000004, 0x20000020);
        let mut cache = Cache::default();
        let mut d = initial.clone();
        assert_eq!(cache.replay(&mut d, &bus, 0, 2), 0);
        assert_eq!(cache.replay(&mut d, &bus, 0, 2), 2);
        assert_eq!(d.read_reg(72), 3);
        assert!(d.channel_snapshot(1).busy);
        bus.sram_mut().write32(0x20000004, 0x20000024);
        let mut d = initial.clone();
        assert_eq!(cache.replay(&mut d, &bus, 0, 2), 0);
        assert_eq!(
            postcard::to_allocvec(&d).unwrap(),
            postcard::to_allocvec(&initial).unwrap()
        );
    }
}
