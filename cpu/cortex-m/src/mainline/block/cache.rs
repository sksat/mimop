use super::{Block, MAX_BLOCK_INSNS, MainlineProfile};
use std::{fmt, marker::PhantomData};

pub(super) const SLOTS: usize = 1024;

const BUILD_TICKS_PER_INSN: u64 = 64;
const FULL_BLOCK_TICKS: u64 = MAX_BLOCK_INSNS as u64 * BUILD_TICKS_PER_INSN;
const MAX_BUILD_CREDIT: u64 = SLOTS as u64 * FULL_BLOCK_TICKS;

/// Automatic builds spend credit per admitted instruction, with a minimum
/// charge of one for negative entries. Emulated ticks give both cores one
/// deterministic budget even when conflicting PCs force repeated rebuilds.
/// Initial and idle credit cover one cache refill with full blocks.
///
/// Profile-specific derived data. Exclude from snapshot serialization and
/// equality, since replacement history has no architectural significance.
pub struct BlockCache<P: MainlineProfile> {
    pub(super) slots: Box<[Block; SLOTS]>,
    pub(super) epoch: u32,
    now: u64,
    last_refill: u64,
    build_credit: u64,
    built_instructions: u64,
    refusals: u64,
    profile: PhantomData<P>,
}

impl<P: MainlineProfile> Default for BlockCache<P> {
    fn default() -> Self {
        Self {
            epoch: 1,
            now: 0,
            last_refill: 0,
            build_credit: MAX_BUILD_CREDIT,
            built_instructions: 0,
            refusals: 0,
            slots: vec![Block::EMPTY; SLOTS]
                .into_boxed_slice()
                .try_into()
                .unwrap_or_else(|_| unreachable!()),
            profile: PhantomData,
        }
    }
}

impl<P: MainlineProfile> fmt::Debug for BlockCache<P> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BlockCache").finish_non_exhaustive()
    }
}

impl<P: MainlineProfile> BlockCache<P> {
    fn index(pc: u32) -> usize {
        // Adding the window number separates equal offsets of nearby windows,
        // as in functions with a common alignment. Loops shorter than a
        // window still never evict their own blocks, wherever they start.
        ((pc >> 1).wrapping_add(pc >> (1 + SLOTS.ilog2()))) as usize & (SLOTS - 1)
    }

    // SLOTS keeps non-chainable exits distinct without losing the architectural PC.
    pub(super) fn chain_slot(pc: u32) -> u16 {
        const { assert!(SLOTS <= u16::MAX as usize) };
        if pc >= 0xf000_0000 || pc & 1 != 0 {
            SLOTS as u16
        } else {
            Self::index(pc) as u16
        }
    }

    /// Supply the shared emulated tick before each chain attempt.
    #[inline]
    pub fn set_tick(&mut self, now: u64) {
        self.now = now;
    }

    pub fn built_instructions(&self) -> u64 {
        self.built_instructions
    }

    /// Compare before and after an attempt to detect any build denied for lack of credit.
    pub fn refusals(&self) -> u64 {
        self.refusals
    }

    /// Odd tags cannot match an aligned Thumb PC.
    pub fn clear(&mut self) {
        self.now = 0;
        self.last_refill = 0;
        self.build_credit = MAX_BUILD_CREDIT;
        for block in self.slots.iter_mut() {
            block.pc = Block::EMPTY.pc;
        }
    }

    /// Tag hit only. Call [`Block::matches`] with live executable bytes at `pc` before use.
    #[inline(always)]
    pub fn lookup(&self, pc: u32) -> Option<&Block> {
        let block = &self.slots[Self::index(pc)];
        (pc & 1 == 0 && block.pc == pc).then_some(block)
    }

    /// Start a new validation lifetime after any possible external change.
    #[inline]
    pub fn begin_chain(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        if self.epoch == 0 {
            for slot in self.slots.iter_mut() {
                slot.stamp = 0;
            }
            self.epoch = 1;
        }
    }

    /// Start reuse after plain validation of the probe and, on a successful
    /// redirect, the loop head. Both ranges must have been protected from
    /// writes since validation, just as for [`Self::chain_block`].
    #[inline]
    pub fn begin_chain_with_entry(&mut self, probe: u32, head: u32) {
        self.begin_chain();
        for pc in [probe, head] {
            let slot = &mut self.slots[Self::index(pc)];
            if slot.pc == pc && slot.runnable() {
                slot.stamp = self.epoch;
            }
        }
    }

    /// Returns a runnable block and whether validation was reused. Until the next
    /// `begin_chain`, keep fetch permissions fixed and stop after any store
    /// overlapping the hull of all runnable candidates' [`Block::code_range`]s.
    #[inline(always)]
    pub fn chain_block<'b>(
        &mut self,
        pc: u32,
        live: impl FnOnce() -> Option<&'b [u8]>,
    ) -> Option<(&Block, bool)> {
        self.chain_block_if(pc, live, |_| true)
    }

    /// Apply a chain-wide admission rule before stamping a new successor.
    /// A stamp also proves admission for direct jumps in `execute_lowered_chain`,
    /// so the rule must stay fixed and cover any pre-stamped entry blocks.
    #[inline(always)]
    pub fn chain_block_if<'b>(
        &mut self,
        pc: u32,
        live: impl FnOnce() -> Option<&'b [u8]>,
        admit: impl FnOnce(&Block) -> bool,
    ) -> Option<(&Block, bool)> {
        debug_assert_eq!(pc & 1, 0);
        let index = Self::index(pc);
        if self.slots[index].pc == pc && self.slots[index].stamp == self.epoch {
            return Some((&self.slots[index], true));
        }
        if !self.validate(index, pc, live()?) {
            return None;
        }
        let slot = &mut self.slots[index];
        if !slot.runnable() || !admit(slot) {
            return None;
        }
        slot.stamp = self.epoch;
        Some((slot, false))
    }

    /// Both positive and negative hits require the current executable window.
    #[inline(always)]
    pub fn validated(&mut self, pc: u32, live: &[u8]) -> Option<&Block> {
        debug_assert_eq!(pc & 1, 0);
        let index = Self::index(pc);
        self.validate(index, pc, live).then_some(&self.slots[index])
    }

    #[inline(always)]
    fn validate(&mut self, index: usize, pc: u32, live: &[u8]) -> bool {
        let slot = &self.slots[index];
        (slot.pc == pc && slot.matches(live)) || self.try_build(index, pc, live)
    }

    // Keep the replacement block off the validation hit path's stack frame.
    #[cold]
    #[inline(never)]
    fn try_build(&mut self, index: usize, pc: u32, live: &[u8]) -> bool {
        // A restored clock can move backwards. Rebase even on refusal.
        let elapsed = self.now.saturating_sub(self.last_refill);
        self.last_refill = self.now;
        self.build_credit = self
            .build_credit
            .saturating_add(elapsed)
            .min(MAX_BUILD_CREDIT);
        if self.build_credit < FULL_BLOCK_TICKS {
            self.refusals += 1;
            return false;
        }
        let block = Block::build::<P>(pc, live);
        let count = block.instructions().len() as u64;
        self.build_credit -= count.max(1) * BUILD_TICKS_PER_INSN;
        self.built_instructions += count;
        self.slots[index] = block;
        true
    }

    /// Build from the current executable window starting at the aligned Thumb PC.
    pub fn fill(&mut self, pc: u32, live: &[u8]) -> &Block {
        let slot = &mut self.slots[Self::index(pc)];
        *slot = Block::build::<P>(pc, live);
        self.built_instructions += slot.instructions().len() as u64;
        slot
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::test_profile::TestProfile;
    use super::*;

    type Cache = BlockCache<TestProfile>;
    const WINDOW: u32 = 2 * SLOTS as u32;

    fn alias_of_zero() -> u32 {
        (WINDOW..2 * WINDOW)
            .step_by(2)
            .find(|&pc| Cache::index(pc) == Cache::index(0))
            .unwrap()
    }

    fn full_loop() -> Vec<u8> {
        let mut code = [0x3001; MAX_BLOCK_INSNS];
        code[MAX_BLOCK_INSNS - 1] = 0xe7ef;
        bytes(&code)
    }

    #[test]
    fn charges_actual_length_but_requires_room_for_a_full_block() {
        let mut cache = Cache::default();
        cache.validated(0, &[0xfe, 0xe7]).unwrap();
        assert_eq!(cache.build_credit, MAX_BUILD_CREDIT - 64);
        cache.validated(2, &full_loop()).unwrap();
        assert_eq!(cache.build_credit, MAX_BUILD_CREDIT - 64 - 1024);
        assert!(!cache.validated(4, &[0, 0xde]).unwrap().runnable());
        assert_eq!(cache.build_credit, MAX_BUILD_CREDIT - 64 - 1024 - 64);
        cache.build_credit = FULL_BLOCK_TICKS - 1;
        assert!(cache.validated(6, &[0xfe, 0xe7]).is_none());
        cache.set_tick(1);
        cache.validated(6, &[0xfe, 0xe7]).unwrap();
        assert_eq!(cache.build_credit, FULL_BLOCK_TICKS - 64);
    }

    fn spend_refill(cache: &mut Cache) {
        let code = full_loop();
        for i in 0..SLOTS {
            assert!(cache.validated(2 * i as u32, &code).is_some());
        }
        assert!(cache.validated(alias_of_zero(), &code).is_none());
    }

    #[test]
    fn refused_conflict_preserves_resident_and_stamp_until_refill() {
        let mut cache = Cache::default();
        spend_refill(&mut cache);
        let alias = alias_of_zero();
        let code = full_loop();
        cache.begin_chain();
        cache.chain_block(0, || Some(&code)).unwrap();
        cache.set_tick(FULL_BLOCK_TICKS - 1);
        assert!(cache.chain_block(alias, || Some(&code)).is_none());
        assert!(cache.chain_block(0, || None).unwrap().1);
        assert!(cache.validated(0, &code).unwrap().self_loop());
        cache.set_tick(FULL_BLOCK_TICKS);
        assert!(cache.validated(alias, &[0xfe, 0xe7]).is_some());
        assert!(cache.validated(0, &code).is_none());
        assert_eq!(
            cache.built_instructions(),
            (SLOTS * MAX_BLOCK_INSNS) as u64 + 1
        );
        assert_eq!(cache.refusals(), 3);
    }

    #[test]
    fn idle_credit_is_capped_and_clear_restarts_time() {
        let mut cache = Cache::default();
        spend_refill(&mut cache);
        cache.set_tick(u64::MAX);
        let changed = bytes(&[0x3002; MAX_BLOCK_INSNS]);
        for i in 0..SLOTS {
            assert!(cache.validated(2 * i as u32, &changed).is_some());
        }
        assert!(cache.validated(0, &full_loop()).is_none());
        cache.clear();
        cache.set_tick(0);
        spend_refill(&mut cache);
        cache.set_tick(FULL_BLOCK_TICKS);
        assert!(cache.validated(alias_of_zero(), &full_loop()).is_some());
    }

    #[test]
    fn backwards_time_grants_no_credit_and_rebases_refill() {
        let mut cache = Cache::default();
        cache.set_tick(10 * FULL_BLOCK_TICKS);
        spend_refill(&mut cache);
        cache.set_tick(0);
        assert!(cache.validated(alias_of_zero(), &full_loop()).is_none());
        cache.set_tick(FULL_BLOCK_TICKS);
        assert!(cache.validated(alias_of_zero(), &full_loop()).is_some());
    }

    #[test]
    fn refused_rewrite_never_returns_stale_code() {
        let mut cache = Cache::default();
        spend_refill(&mut cache);
        let changed = &[1, 0x30];
        assert!(cache.validated(0, changed).is_none());
        let code = full_loop();
        cache.begin_chain();
        assert!(cache.chain_block(0, || Some(changed)).is_none());
        assert!(cache.chain_block(0, || Some(&code)).unwrap().0.self_loop());
        assert_eq!(cache.built_instructions(), (SLOTS * MAX_BLOCK_INSNS) as u64);
    }

    #[test]
    fn code_shorter_than_a_window_never_conflicts_with_itself() {
        for base in [0x2000_0000, 0x1000_0000, 0x1000_07c2, 0x201f_f802] {
            let mut seen = [false; SLOTS];
            for offset in (0..WINDOW - 2).step_by(2) {
                let slot = Cache::index(base + offset);
                assert!(!seen[slot], "collision at {base:#x} + {offset:#x}");
                seen[slot] = true;
            }
        }
    }

    #[test]
    fn equal_offsets_use_distinct_slots_across_consecutive_windows() {
        for offset in (0..WINDOW).step_by(2) {
            let mut seen = [false; SLOTS];
            for window in 0..SLOTS as u32 {
                let pc = 0x1000_0000 + window * WINDOW + offset;
                let slot = Cache::index(pc);
                assert!(!seen[slot], "collision at {pc:#x}");
                seen[slot] = true;
            }
        }
    }

    #[test]
    fn chain_slot_matches_index_only_for_chainable_targets() {
        for pc in [0, 0x1000_0800, 0x2000_1234, 0xefff_fffe] {
            assert_eq!(Cache::chain_slot(pc) as usize, Cache::index(pc));
        }
        for pc in [1, 0x2000_0801, 0xf000_0000, 0xffff_fffe, u32::MAX] {
            assert_eq!(Cache::chain_slot(pc) as usize, SLOTS);
        }
    }

    fn bytes(code: &[u16]) -> Vec<u8> {
        code.iter().flat_map(|hw| hw.to_le_bytes()).collect()
    }

    #[test]
    fn chain_entry_reuses_probe_and_head_but_no_previous_stamps() {
        let mut cache = BlockCache::<TestProfile>::default();
        let live = bytes(&[0x3401, 0xd1fd]);
        cache.begin_chain();
        cache.chain_block(0x40, || Some(&live)).unwrap();
        let head = cache
            .validated(0x1002, &live[2..])
            .unwrap()
            .loop_head_hint()
            .unwrap();
        assert!(cache.validated(head, &live).unwrap().self_loop());

        cache.begin_chain_with_entry(0x1002, head);
        assert!(cache.chain_block(0x1002, || None).unwrap().1);
        assert!(cache.chain_block(head, || None).unwrap().1);
        assert!(cache.chain_block(0x40, || None).is_none());

        cache.begin_chain();
        assert!(cache.chain_block(head, || None).is_none());
        assert!(!cache.validated(head, &bytes(&[0xde00])).unwrap().runnable());
        cache.begin_chain_with_entry(0x1002, head);
        assert!(cache.chain_block(head, || None).is_none());
    }

    #[test]
    fn rejected_successor_never_receives_a_chain_stamp() {
        let mut cache = BlockCache::<TestProfile>::default();
        let live = bytes(&[0xe7fe]);
        cache.begin_chain();
        cache.chain_block(0, || Some(&live)).unwrap();
        cache.begin_chain();
        assert!(cache.chain_block_if(0, || Some(&live), |_| false).is_none());
        assert!(cache.chain_block(0, || None).is_none());
    }

    #[test]
    fn chain_stamp_reuses_only_the_same_tag_and_epoch() {
        let mut cache = BlockCache::<TestProfile>::default();
        let live = bytes(&[0xe7fe]);
        cache.begin_chain();
        assert!(!cache.chain_block(0, || Some(&live)).unwrap().1);
        assert!(
            cache
                .chain_block(0, || panic!("redundant fetch"))
                .unwrap()
                .1
        );
        cache.begin_chain();
        assert!(cache.chain_block(0, || None).is_none());
        let changed = bytes(&[0x3401]);
        let (block, reused) = cache.chain_block(0, || Some(&changed)).unwrap();
        assert!(!reused && block.matches(&changed));
        let alias = alias_of_zero();
        assert!(!cache.chain_block(alias, || Some(&live)).unwrap().1);
        assert!(cache.chain_block(0, || None).is_none());
    }

    #[test]
    fn chain_epoch_wrap_discards_old_stamps() {
        let mut cache = BlockCache::<TestProfile> {
            epoch: u32::MAX,
            ..Default::default()
        };
        cache.begin_chain();
        cache.chain_block(0, || Some(&[0xfe, 0xe7])).unwrap();
        cache.epoch = u32::MAX;
        cache.begin_chain();
        assert_eq!(cache.epoch, 1);
        assert!(cache.chain_block(0, || None).is_none());
    }

    #[test]
    fn chain_negative_hit_always_checks_live_bytes() {
        let mut cache = BlockCache::<TestProfile>::default();
        cache.begin_chain();
        assert!(cache.chain_block(0, || Some(&[0, 0xde])).is_none());
        let (block, reused) = cache.chain_block(0, || Some(&[0xfe, 0xe7])).unwrap();
        assert!(!reused && block.self_loop());
    }

    #[test]
    fn cache_hits_still_require_validation_and_aliases_replace() {
        let mut cache = BlockCache::<TestProfile>::default();
        let live = bytes(&[0xbf00]);
        assert!(cache.lookup(0).is_none());
        cache.fill(0, &live);
        assert!(cache.lookup(0).unwrap().matches(&live));
        assert!(!cache.lookup(0).unwrap().matches(&[0, 0]));
        let alias = alias_of_zero();
        assert!(cache.lookup(alias).is_none());
        cache.fill(alias, &bytes(&[0xde00]));
        assert!(cache.lookup(alias).unwrap().instructions().is_empty());
        assert!(cache.lookup(0).is_none());
        cache.fill(alias, &bytes(&[0xe7fe]));
        assert!(cache.lookup(alias).unwrap().self_loop());
    }
}
