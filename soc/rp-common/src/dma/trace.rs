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

const SNIFF: u32 = 0x50000438;

#[derive(Default, Copy, Clone)]
struct Operand {
    src: u32,
    dst: u32,
    channel: u8,
}

#[derive(Default)]
struct Trace {
    changes: [Change; 6],
    controls: [(u32, u32); MAX_GRANTS as usize],
    ops: [Operand; MAX_GRANTS as usize],
    operands: u8,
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
            let channel = off < 0x300;
            let sniff = dst & !0x3000 == SNIFF;
            let store = bus.sram().contains(dst) && next.channels[i].remaining == 1;
            if (src | dst) & 3 != 0 || !(channel || sniff || store) {
                break;
            }
            let value = if src == SNIFF {
                if channel {
                    break;
                }
                next.read_reg(0x438)
            } else {
                if !(bus.xip().contains(src) || bus.sram().contains(src)) {
                    break;
                }
                let Some(v) = bus.read32_memory(src) else {
                    break;
                };
                v
            };
            // §2.5.6.2. Only control operands may be checked ahead
            // of time. Stop before a read fed by an earlier SRAM store.
            if channel && bus.sram().contains(src) {
                if t.ops[..t.operands as usize].iter().any(|op| op.dst == src) {
                    break;
                }
                t.controls[t.checks as usize] = (src, value);
                t.checks += 1;
            }
            // §2.5.5.2. The data path is ordered and independent of
            // arbitration. Use the live sniffer configuration and data.
            if !channel || next.channels[i].ctrl & (1 << 23) != 0 {
                t.ops[t.operands as usize] = Operand {
                    src,
                    dst,
                    channel: i as u8,
                };
                t.operands += 1;
            }
            // §2.5.2. A completing grant also observes the chain target,
            // even when that channel is disabled or already running.
            let ch = &next.channels[i];
            let chain = usize::from(ch.decoded.chain_to);
            if ch.remaining == 1 && chain < NUM_CHANNELS {
                touched |= 1 << chain;
            }
            let v = next.retire_sleeping(i, value);
            touched |= 1 << i;
            if channel {
                let target = (off / CH_STRIDE) as usize;
                let mut blocked = waiting;
                next.write_sleeping(dst, v, &mut blocked, Tick(0));
                if blocked != waiting
                    || next.channels[target].ctrl != d.channels[target].ctrl
                    || next.channels[target].error_bits != d.channels[target].error_bits
                {
                    return None;
                }
                touched |= 1 << target;
            }
            if next.has_pending_settle() {
                return None;
            }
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
    fn execute(
        &self,
        d: &mut DmaController,
        bus: &mut SimpleBus,
        code: impl Fn(u32) -> bool,
    ) -> bool {
        let ops = &self.ops[..self.operands as usize];
        if ops
            .iter()
            .any(|op| bus.sram().contains(op.dst) && code(op.dst))
        {
            return false;
        }
        for op in ops {
            let v = if op.src == SNIFF {
                d.read_reg(0x438)
            } else {
                bus.read32_memory(op.src).expect("validated memory operand")
            };
            let v = d.process_data(op.channel as usize, v);
            if op.dst & !0x3000 == SNIFF {
                let (kind, _) = WriteKind::from_apb_address(op.dst);
                d.effects.write(24, v, kind, Tick(0));
            } else if bus.sram().contains(op.dst) {
                assert!(bus.sram_mut().write32(op.dst, v));
            }
        }
        true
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
        bus: &mut SimpleBus,
        waiting: u32,
        limit: u64,
        code: impl Fn(u32) -> bool,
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
            && t.execute(d, bus, code)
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
        assert_eq!(cache.replay(&mut d, &mut bus, 0, 2, |_| false), 0);
        assert_eq!(cache.replay(&mut d, &mut bus, 0, 2, |_| false), 2);
        assert_eq!(d.read_reg(72), 3);
        assert!(d.channel_snapshot(1).busy);
        bus.sram_mut().write32(0x20000004, 0x20000024);
        let mut d = initial.clone();
        assert_eq!(cache.replay(&mut d, &mut bus, 0, 2, |_| false), 0);
        assert_eq!(
            postcard::to_allocvec(&d).unwrap(),
            postcard::to_allocvec(&initial).unwrap()
        );
    }
    #[test]
    fn ordered_operands() {
        for mode in [0, 1, 2, 3, 14, 15] {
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
                (0x434, 1 | (mode << 5) | 512 | 1024),
                (0, 0x20000000),
                (4, 0x50001438),
                (8, 1),
                (64, 0x50000438),
                (68, 0x20000004),
                (72, 1),
                (80, flags | (2 << 11)),
                (128, 0x20000004),
                (132, 0x500000c0),
                (136, 1),
                (144, flags | (2 << 11)),
                (12, flags | (1 << 11) | (1 << 23) | (1 << 22)),
            ] {
                initial.write_reg(o, v, WriteKind::Normal);
            }
            let mut cache = Cache::default();
            for word in [0, 77, 0xabcdefab, 0xf0] {
                bus.sram_mut().write32(0x20000000, word);
                let mut d = initial.clone();
                let n = cache.replay(&mut d, &mut bus, 0, 3, |_| false);
                if word == 0 {
                    assert_eq!(n, 0);
                    continue;
                }
                // The third grant consumes a newly written control operand.
                assert_eq!(n, 2);
                let mut r = initial.clone();
                let v = r.process_data(0, word);
                r.commit_transfer(0);
                r.write_reg(0x438, v, WriteKind::Xor);
                let out = r.read_reg(0x438);
                r.commit_transfer(1);
                assert_eq!(bus.sram().read32(0x20000004), Some(out));
                assert_eq!(
                    postcard::to_allocvec(&d).unwrap(),
                    postcard::to_allocvec(&r).unwrap()
                );
            }
        }
    }
}
