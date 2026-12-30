//! Decides when the block cache may build (DESIGN.md §12.1).
//!
//! One unit is the host work that one instruction saves when it runs from a
//! block instead of the per-tick loop, about 32 host instructions. Building n
//! instructions costs 10 * (n + 2) units and validating a block costs 8.
//! After the initial allowance, builds may spend what blocks have saved plus
//! one unit per 96 ticks, and refused attempts may lose one more unit per
//! 96 ticks. These are estimates, so the bound is on estimated cost.
//!
//! Credit returns in bursts of at least 64 full blocks. Between bursts the
//! resident blocks stay, so a sweep over more code than the cache holds runs
//! part of it from blocks instead of replacing them one by one.

use super::{MAX_BLOCK_INSNS, SLOTS};

const FULL: u64 = 10 * (MAX_BLOCK_INSNS as u64 + 2);
const CAP: u64 = SLOTS as u64 * FULL;
const REFILL: u64 = 64 * FULL;
const TICKS_PER_UNIT: u64 = 96;
const VALIDATION: u64 = 8;

#[derive(Default, Clone, Copy)]
struct Mark {
    tick: u64,
    blocks: u64,
    fresh: u64,
}

pub(super) struct Budget {
    pub(super) fresh: u64,
    pub(super) pending: bool,
    pub(super) credit: u64,
    pub(super) spent: u64,
    pub(super) refusals: u64,
    refill: Mark,
    refusal: Mark,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            fresh: 0,
            pending: false,
            credit: CAP,
            spent: 0,
            refusals: 0,
            refill: Mark::default(),
            refusal: Mark::default(),
        }
    }
}

impl Budget {
    pub(super) fn can_build(&mut self) -> bool {
        if self.credit >= FULL {
            return true;
        }
        self.pending = true;
        self.refusals = self.refusals.saturating_add(1);
        false
    }

    pub(super) fn charge(&mut self, count: u64) {
        // Admission reserves enough for any block, including a negative entry.
        let cost = count.saturating_add(2).saturating_mul(10);
        self.credit = self.credit.saturating_sub(cost);
        self.spent = self.spent.saturating_add(cost);
    }

    pub(super) fn settle(&mut self, tick: u64, blocks: u64, extra_loss: u64) -> u64 {
        self.pending = false;
        let here = Mark {
            tick,
            blocks,
            fresh: self.fresh,
        };
        let last = self.refusal;
        self.refusal = here;
        // Refusal marks are always at least as recent as refill marks.
        if tick < last.tick || blocks < last.blocks {
            self.refill = here;
            return 0;
        }
        let validation_cost = |mark: Mark| {
            self.fresh
                .saturating_sub(mark.fresh)
                .saturating_mul(VALIDATION)
        };
        let earned = (blocks - self.refill.blocks)
            .saturating_sub(validation_cost(self.refill))
            .saturating_add((tick - self.refill.tick) / TICKS_PER_UNIT);
        if earned >= REFILL {
            self.credit = self.credit.saturating_add(earned).min(CAP);
            self.refill = here;
            return 0;
        }
        // The entry of the refused chain is one more validation.
        VALIDATION
            .saturating_add(validation_cost(last))
            .saturating_add(extra_loss)
            .saturating_sub(blocks - last.blocks)
            .saturating_mul(TICKS_PER_UNIT)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refill_requires_net_savings_or_time() {
        let mut b = Budget {
            credit: 0,
            fresh: 1,
            ..Budget::default()
        };
        assert_eq!(b.settle(0, REFILL + 7, 0), 0);
        assert_eq!(b.credit, 0);
        assert_eq!(b.settle(0, REFILL + 8, 0), 0);
        assert_eq!(b.credit, REFILL);
        assert_eq!(b.settle(REFILL * 96 - 1, REFILL + 8, 0), 8 * 96);
        assert_eq!(b.settle(REFILL * 96, REFILL + 8, 0), 0);
        assert_eq!(b.credit, 2 * REFILL);
    }

    #[test]
    fn loss_is_local_to_each_attempt() {
        let mut b = Budget {
            fresh: 3,
            ..Budget::default()
        };
        assert_eq!(b.settle(10, 10, 64), (8 * 4 + 64 - 10) * 96);
        b.fresh += 1;
        assert_eq!(b.settle(100, 26, 0), 0);
        assert_eq!(b.settle(101, 26, u64::MAX), u64::MAX);
        b.fresh = u64::MAX;
        assert_eq!(b.settle(102, 26, 1), u64::MAX);
        assert_eq!(b.settle(u64::MAX, u64::MAX, 0), 0);
        assert_eq!(b.credit, CAP);
    }

    #[test]
    fn either_clock_can_rebase_both_marks() {
        for (now, ticks) in [(0, 2 * REFILL), (2 * REFILL * 96, 0)] {
            let mut b = Budget {
                credit: 0,
                ..Budget::default()
            };
            b.settle(10, 10, 0);
            b.settle(now, ticks, 0);
            assert_eq!(b.credit, 0);
            assert_eq!(b.settle(now, ticks, 0), 8 * 96);
            assert_eq!(b.settle(now, ticks + REFILL, 0), 0);
            assert_eq!(b.credit, REFILL);
        }
    }
}
