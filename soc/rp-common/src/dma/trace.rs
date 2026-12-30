//! RP2040 §2.5.2–3. Partial evaluation of uncontested sleeping grants.
use super::*;
use crate::bus::SimpleBus;

const SLOTS: usize = 512;
const MAX_GRANTS: u8 = 16;
const MAX_TOUCHED: usize = 5;
const WAYS: usize = 4;

#[derive(Default, Clone, Copy)]
struct Change {
    channel: u8,
    ctrl: u32,
    before: [u32; 4],
}
fn words(c: &DmaChannel) -> [u32; 4] {
    [c.read_addr, c.write_addr, c.trans_count_reload, c.remaining]
}

const SNIFF: u32 = 0x5000_0438;

#[derive(Default, Copy, Clone)]
struct Operand {
    src: u32,
    dst: u32,
    channel: u8,
}

#[derive(Default)]
struct Trace {
    changes: [Change; MAX_TOUCHED],
    exits: [Exit; MAX_GRANTS as usize],
    controls: [(u32, u32); MAX_GRANTS as usize],
    ops: [Operand; MAX_GRANTS as usize],

    grants: u8,
    busy: u32,
    waiting: u32,
    special: u32,
}

// §2.5.3. PIO may change DREQ after any grant. Index the exact
// materialised state by prefix length, including both priority cursors.
#[derive(Default, Copy, Clone)]
struct Exit {
    after: [[u32; 4]; MAX_TOUCHED],
    busy: u16,
    raised: u16,
    stores: u16,
    writer: u8,
    high: u8,
    low: u8,
    checks: u8,
    operands: u8,
    count: u8,
}

impl Trace {
    // Run the existing word interpreter on a private controller. Only
    // assignments still visible on exit need to be materialised.
    fn record(d: &DmaController, bus: &SimpleBus, waiting: u32, limit: u8) -> Option<Self> {
        if d.has_pending_settle() || d.abort_retiring != 0 {
            return None;
        }
        let mut next = d.clone();
        next.intr = 0;
        // Uncontested grants cannot read the priority cursors. A sentinel
        // distinguishes a cursor assignment from an untouched live value.
        next.effects.high_next = u8::MAX;
        next.effects.low_next = u8::MAX;
        let mut touched = 0u32;
        let mut seen = 0;
        let mut exit = Exit::default();
        let mut t = Self {
            busy: d.busy_mask,
            waiting,
            special: d.effects.special & waiting,
            ..Default::default()
        };
        'record: while t.grants < limit {
            let Some((i, src, dst)) = next.uncontested_word(waiting) else {
                break;
            };
            let off = dst.wrapping_sub(0x5000_0000);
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
                if t.ops[..exit.operands as usize]
                    .iter()
                    .any(|op| op.dst == src)
                {
                    break;
                }
                t.controls[exit.checks as usize] = (src, value);
                exit.checks += 1;
            }
            // §2.5.5.2. The data path is ordered and independent of
            // arbitration. Use the live sniffer configuration and data.
            if !channel || next.channels[i].ctrl & (1 << 23) != 0 {
                if store {
                    exit.stores |= 1 << exit.operands;
                }
                t.ops[exit.operands as usize] = Operand {
                    src,
                    dst,
                    channel: i as u8,
                };
                exit.operands += 1;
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
                    break 'record;
                }
                touched |= 1 << target;
            }
            if next.has_pending_settle() {
                break 'record;
            }
            let mut added = touched & !seen;
            while added != 0 {
                let k = added.trailing_zeros() as usize;
                added &= added - 1;
                let c = &d.channels[k];
                if c.mode != 0
                    || c.credit != 0
                    || c.error_bits != 0
                    || c.busy != (d.busy_mask & (1 << k) != 0)
                {
                    break 'record;
                }
                if exit.count as usize == t.changes.len() {
                    break 'record;
                }
                t.changes[exit.count as usize] = Change {
                    channel: k as u8,
                    ctrl: c.ctrl,
                    before: words(c),
                };
                exit.count += 1;
            }
            seen = touched;
            for (dst, change) in exit.after.iter_mut().zip(&t.changes[..exit.count as usize]) {
                *dst = words(&next.channels[change.channel as usize]);
            }
            exit.raised = next.intr as u16;
            exit.writer = next.last_writer?;
            exit.busy = next.busy_mask as u16;
            exit.high = next.effects.high_next;
            exit.low = next.effects.low_next;
            t.exits[t.grants as usize] = exit;
            t.grants += 1;
        }
        if t.grants < 2 {
            return None;
        }
        Some(t)
    }
    #[inline]
    fn matches(&self, exit: &Exit, d: &DmaController, waiting: u32) -> bool {
        self.busy == d.busy_mask
            && self.waiting == waiting
            && self.special == d.effects.special & waiting
            && !d.has_pending_settle()
            && d.abort_retiring == 0
            && (d.intr | u32::from(exit.raised)) & (d.inte0 | d.inte1) == 0
            && d.intf0 | d.intf1 == 0
            && self.changes[..exit.count as usize].iter().all(|change| {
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
        exit: &Exit,
        d: &mut DmaController,
        bus: &mut SimpleBus,
        code: impl Fn(u32) -> bool,
    ) -> bool {
        let ops = &self.ops[..exit.operands as usize];
        // §2.5.2. Only SRAM destinations can invalidate fetched code.
        // Check the complete prefix before applying any sniffer effects.
        let mut stores = exit.stores;
        while stores != 0 {
            let i = stores.trailing_zeros() as usize;
            if code(self.ops[i].dst) {
                return false;
            }
            stores &= stores - 1;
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
    fn install(&self, exit: &Exit, d: &mut DmaController) {
        for (change, after) in self.changes[..exit.count as usize].iter().zip(&exit.after) {
            let c = &mut d.channels[change.channel as usize];
            [c.read_addr, c.write_addr, c.trans_count_reload, c.remaining] = *after;
            c.busy = u32::from(exit.busy) & (1 << change.channel) != 0;
        }
        d.busy_mask = u32::from(exit.busy);
        d.intr |= u32::from(exit.raised);
        d.last_writer = Some(exit.writer);
        if exit.high != u8::MAX {
            d.effects.high_next = exit.high;
        }
        if exit.low != u8::MAX {
            d.effects.low_next = exit.low;
        }
    }
}

#[derive(Default)]
struct Slot {
    tag: u32,
    heat: u8,
    misses: u8,
    trace: Trace,
}

/// Keep with the bus. Discard on any XIP change, clone or restore.
#[derive(Default)]
pub struct Cache {
    slots: Box<[Slot]>,
    cold: u16,
    backoff: u16,
}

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
        i: usize,
    ) -> u64 {
        let c = &d.channels[i];
        let (src, dst) = (c.read_addr, c.write_addr);
        if limit < 2 {
            return 0;
        }
        if self.slots.is_empty() {
            self.slots = (0..SLOTS).map(|_| Slot::default()).collect();
        }
        // §2.5.2. The chain target pointer helps distinguish successors.
        let chain = usize::from(c.decoded.chain_to);
        let successor = if c.remaining == 1 && chain < NUM_CHANNELS {
            d.channels[chain].read_addr.rotate_left(9)
        } else {
            0
        };
        let tag = (src ^ dst.rotate_left(16) ^ successor ^ d.busy_mask.rotate_left(18))
            .wrapping_mul(0x9e3779b9);
        let index = (tag >> (32 - SLOTS.ilog2())) as usize;
        let slot = if self.slots[index].tag == tag && self.slots[index].heat != 0 {
            &mut self.slots[index]
        } else {
            let Some(slot) = self.secondary(index, tag) else {
                return 0;
            };
            slot
        };
        if slot.heat == 1 {
            slot.heat = 2;
            slot.trace = Trace::record(d, bus, waiting, MAX_GRANTS).unwrap_or_default();
        }
        let t = &slot.trace;
        let n = limit.min(t.grants.into());
        if n == 0 {
            // A previously ineligible path can become recordable again.
            slot.misses = slot.misses.wrapping_add(1);
            if slot.misses == 0 {
                slot.heat = 1;
            }
            return 0;
        }
        let exit = &t.exits[n as usize - 1];
        if t.matches(exit, d, waiting)
            && t.controls[..exit.checks as usize]
                .iter()
                .all(|&(src, v)| bus.sram().read_bytes(src) == Some(v.to_le_bytes()))
            && t.execute(exit, d, bus, code)
        {
            slot.heat = 8;
            slot.misses = 0;
            t.install(exit, d);
            return n;
        }
        // Occasional changes take the word loop. Relearn only after
        // repeated failures of an otherwise hot control path.
        slot.misses = slot.misses.wrapping_add(1);
        if slot.misses == 32 {
            slot.heat = 1;
            slot.misses = 0;
        }
        0
    }

    #[inline(never)]
    fn secondary(&mut self, index: usize, tag: u32) -> Option<&mut Slot> {
        // Back off only on secondary probes. Direct hits keep working
        // even when a stream of new addresses fills other sets.
        if self.backoff != 0 {
            self.backoff -= 1;
            return None;
        }
        let slots = &mut self.slots;
        let mut victim = index;
        for probe in 0..WAYS {
            let k = index ^ probe;
            if slots[k].tag == tag && slots[k].heat != 0 {
                self.cold = 0;
                return Some(&mut slots[k]);
            }
            if slots[k].heat < slots[victim].heat {
                victim = k;
            }
        }
        self.cold += 1;
        if usize::from(self.cold) == 2 * SLOTS {
            self.backoff = SLOTS as u16;
            self.cold = 0;
        }
        let slot = &mut slots[victim];
        if slot.heat > 2 {
            slot.heat -= 1;
            return None;
        }
        slot.tag = tag;
        slot.heat = 1;
        slot.misses = 0;
        None
    }
}

const _: () = assert!(SLOTS * size_of::<Slot>() + size_of::<Cache>() <= 1024 * 1024);
const _: () = assert!(SLOTS.is_power_of_two() && WAYS.is_power_of_two() && WAYS <= SLOTS);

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
        assert!(!trace.matches(&trace.exits[1], &wrong, 0));
        assert!(!trace.matches(&trace.exits[1], &d, 1));
        assert!(trace.matches(&trace.exits[1], &d, 0));
        trace.install(&trace.exits[1], &mut d);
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
        assert_eq!(cache.replay(&mut d, &mut bus, 0, 2, |_| false, 0), 0);
        assert_eq!(cache.replay(&mut d, &mut bus, 0, 2, |_| false, 0), 2);
        assert_eq!(d.read_reg(72), 3);
        assert!(d.channel_snapshot(1).busy);
        bus.sram_mut().write32(0x20000004, 0x20000024);
        let mut d = initial.clone();
        assert_eq!(cache.replay(&mut d, &mut bus, 0, 2, |_| false, 0), 0);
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
                (64, 0x5000_0438),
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
                let n = cache.replay(&mut d, &mut bus, 0, 3, |_| false, 0);
                if word == 0 {
                    assert_eq!(n, 0);
                    continue;
                }
                // The third grant consumes a newly written control operand.
                assert_eq!(n, 2);
                // Reject a code store before the preceding sniffer write.
                let mut guarded = initial.clone();
                let before = bus.sram().read32(0x20000004);
                assert_eq!(
                    cache.replay(&mut guarded, &mut bus, 0, 2, |addr| addr == 0x20000004, 0),
                    0
                );
                assert_eq!(guarded.read_reg(0x438), initial.read_reg(0x438));
                assert_eq!(bus.sram().read32(0x20000004), before);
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

    #[test]
    fn cold_stream_backs_off() {
        let mut cache = Cache::default();
        let mut bus = SimpleBus::with_map(&MemoryMap {
            rom_base: 0,
            rom_size: 0,
            xip_base: 0x10000000,
            xip_size: 0,
            sram_base: 0x20000000,
            sram_size: 4096,
        });
        let mut d = DmaController::new();
        for i in 0..1024 {
            d.write_reg(0, 0x20000000 + 4 * i, WriteKind::Normal);
            assert_eq!(cache.replay(&mut d, &mut bus, 0, 8, |_| false, 0), 0);
        }
        assert!(cache.backoff > 0);
    }
}
