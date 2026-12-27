use super::{Block, MainlineProfile, budget::Budget};
use std::{fmt, marker::PhantomData};

pub(super) const SLOTS: usize = 1024;
/// No block has a tag here or above. These PCs include exception returns.
const UNTAGGED: u32 = 0xf000_0000;

/// Profile-specific derived data. Exclude from snapshot serialization and
/// equality, since replacement history has no architectural significance.
pub struct BlockCache<P: MainlineProfile> {
    pub(super) slots: Box<[Block; SLOTS]>,
    pub(super) epoch: u32,
    budget: Budget,
    built_instructions: u64,
    profile: PhantomData<P>,
}

impl<P: MainlineProfile> Default for BlockCache<P> {
    fn default() -> Self {
        Self {
            epoch: 1,
            budget: Budget::default(),
            built_instructions: 0,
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

/// Where the cache looks for a PC. Blocks keep the slots of their successors,
/// and a chain keeps the slot of the block that joined it.
#[derive(Clone, Copy)]
pub struct Slot(u16);

impl Slot {
    pub(super) const FIRST: Self = Self(0);
}

impl<P: MainlineProfile> BlockCache<P> {
    fn index(pc: u32) -> usize {
        // Adding the window number separates equal offsets of nearby windows,
        // as in functions with a common alignment. Loops shorter than a
        // window still never evict their own blocks, wherever they start.
        ((pc >> 1).wrapping_add(pc >> (1 + SLOTS.ilog2()))) as usize & (SLOTS - 1)
    }

    pub(super) fn slot(pc: u32) -> Slot {
        const { assert!(SLOTS <= 1 << 16) };
        Slot(Self::index(pc) as u16)
    }

    /// Compare the tag unless the slot came from [`Self::chain_block_if`] and
    /// the cache has not changed since.
    #[inline(always)]
    pub fn at(&self, slot: Slot) -> &Block {
        &self.slots[usize::from(slot.0) & (SLOTS - 1)]
    }

    /// Diagnostic count of instructions built, including explicit fills.
    pub fn built_instructions(&self) -> u64 {
        self.built_instructions
    }

    /// Diagnostic count of denied automatic builds since clear.
    pub fn refusals(&self) -> u64 {
        self.budget.refusals
    }

    /// Diagnostic units spent on automatic builds since clear.
    pub fn build_units(&self) -> u64 {
        self.budget.spent
    }

    /// Validations of chain successors since clear, including misses. The entry
    /// of a chain is not included, whether or not it moved to a loop head.
    pub fn fresh_validations(&self) -> u64 {
        self.budget.fresh
    }

    pub fn refusal_pending(&self) -> bool {
        self.budget.pending
    }

    /// Wait in ticks after a denied build. Both counters include the committed work.
    #[cold]
    pub fn settle_refusal(&mut self, now: u64, block_ticks: u64, extra_loss: u64) -> u64 {
        self.budget.settle(now, block_ticks, extra_loss)
    }

    /// Odd tags cannot match an aligned Thumb PC.
    pub fn clear(&mut self) {
        self.budget = Budget::default();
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
        self.stamp_entry(probe);
        if head != probe {
            self.stamp_entry(head);
        }
    }

    #[inline]
    fn stamp_entry(&mut self, pc: u32) {
        let slot = &mut self.slots[Self::index(pc)];
        if slot.pc == pc && slot.runnable() {
            slot.stamp = self.epoch;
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
        let (slot, reused) = self.chain_block_if(pc, live, |_| true)?;
        Some((self.at(slot), reused))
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
    ) -> Option<(Slot, bool)> {
        debug_assert_eq!(pc & 1, 0);
        let index = Self::index(pc);
        if self.slots[index].pc == pc && self.slots[index].stamp == self.epoch {
            return Some((Slot(index as u16), true));
        }
        let live = live()?;
        self.budget.fresh += 1;
        if !self.hit(index, pc, live) {
            self.try_build(index, pc, live)?;
        }
        let slot = &mut self.slots[index];
        if !slot.runnable() || !admit(slot) {
            return None;
        }
        slot.stamp = self.epoch;
        Some((Slot(index as u16), false))
    }

    /// Both positive and negative hits require the current executable window.
    #[inline(always)]
    pub fn validated(&mut self, pc: u32, live: &[u8]) -> Option<&Block> {
        debug_assert_eq!(pc & 1, 0);
        let index = Self::index(pc);
        if self.hit(index, pc, live) {
            return Some(&self.slots[index]);
        }
        self.try_build(index, pc, live)
    }

    #[inline(always)]
    fn hit(&self, index: usize, pc: u32, live: &[u8]) -> bool {
        let slot = &self.slots[index];
        slot.pc == pc && slot.matches(live)
    }

    // Keep the replacement block off the validation hit path's stack frame.
    #[cold]
    #[inline(never)]
    fn try_build(&mut self, index: usize, pc: u32, live: &[u8]) -> Option<&Block> {
        // Executors follow any stamped tag that equals the next PC, so no
        // block may carry an exception return as its tag. Code never runs here.
        if pc >= UNTAGGED || !self.budget.can_build() {
            return None;
        }
        let block = Block::build::<P>(pc, live);
        let count = block.instructions().len() as u64;
        self.budget.charge(count);
        self.built_instructions += count;
        self.slots[index] = block;
        Some(&self.slots[index])
    }

    /// Build from the current executable window starting at the aligned Thumb PC.
    pub fn fill(&mut self, pc: u32, live: &[u8]) -> &Block {
        debug_assert!(pc & 1 == 0 && pc < UNTAGGED);
        let slot = &mut self.slots[Self::index(pc)];
        *slot = Block::build::<P>(pc, live);
        self.built_instructions += slot.instructions().len() as u64;
        slot
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::test_profile::TestProfile;
    use super::super::MAX_BLOCK_INSNS;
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
        assert_eq!(cache.build_units(), 30);
        cache.validated(2, &full_loop()).unwrap();
        assert_eq!(cache.build_units(), 210);
        assert!(!cache.validated(4, &[0, 0xde]).unwrap().runnable());
        cache.fill(6, &full_loop());
        assert_eq!(cache.build_units(), 230);
        cache.budget.credit = 179;
        assert!(cache.validated(8, &[0xfe, 0xe7]).is_none());
        assert_eq!(cache.build_units(), 230);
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
        assert!(cache.refusal_pending());
        assert!(cache.chain_block(alias, || Some(&code)).is_none());
        assert!(cache.chain_block(0, || None).unwrap().1);
        assert!(cache.validated(0, &code).unwrap().self_loop());
        assert_eq!(cache.refusals(), 2);
        assert_eq!(cache.settle_refusal(64 * 180 * 96, 0, 0), 0);
        assert!(!cache.refusal_pending());
        assert!(cache.validated(alias, &code).is_some());
        assert_eq!(cache.budget.credit, 63 * 180);
        cache.clear();
        assert_eq!(cache.fresh_validations(), 0);
        assert_eq!(cache.build_units(), 0);
        spend_refill(&mut cache);
        assert_eq!(cache.settle_refusal(64 * 180 * 96, 0, 0), 0);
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
    fn index_adds_the_window_number() {
        for pc in (0..1 << 24)
            .step_by(38)
            .chain((0xe000_0000..u32::MAX).step_by(0x1_2346))
        {
            let sum = (pc >> 1) + (pc >> 11);
            assert_eq!(Cache::index(pc), sum as usize % SLOTS, "{pc:#x}");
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
        let before = cache.fresh_validations();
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
        assert!(!cache.chain_block(0x40, || Some(&live)).unwrap().1);
        assert!(cache.chain_block(0x40, || None).unwrap().1);
        assert_eq!(cache.fresh_validations() - before, 1);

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
