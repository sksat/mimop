use serde::{Deserialize, Serialize};

/// Virtual time measured in clock ticks from system start.
/// At 125 MHz (default RP2040 sys_clk), 1 tick = 8ns.
/// u64 gives ~4700 years at 125 MHz, so overflow is not a concern in practice.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
pub struct Tick(pub u64);

/// Duration in ticks (unsigned, for relative time spans).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
pub struct TickDelta(pub u64);

impl Tick {
    pub const ZERO: Tick = Tick(0);

    /// Advance by a delta, returning `None` on overflow.
    #[inline]
    pub fn checked_add(self, delta: TickDelta) -> Option<Tick> {
        self.0.checked_add(delta.0).map(Tick)
    }

    /// Hot-path tick increment. Uses wrapping arithmetic — overflow is
    /// impossible in practice (u64 at 125 MHz = ~4700 years).
    #[inline]
    pub fn advance_one(&mut self) {
        self.0 = self.0.wrapping_add(1);
    }

    /// Compute the elapsed ticks since an earlier tick.
    /// Returns `None` if `earlier` is after `self`.
    #[inline]
    pub fn checked_sub(self, earlier: Tick) -> Option<TickDelta> {
        self.0.checked_sub(earlier.0).map(TickDelta)
    }
}

impl TickDelta {
    pub const ZERO: TickDelta = TickDelta(0);

    #[inline]
    pub fn checked_add(self, other: TickDelta) -> Option<TickDelta> {
        self.0.checked_add(other.0).map(TickDelta)
    }

    #[inline]
    pub fn checked_sub(self, other: TickDelta) -> Option<TickDelta> {
        self.0.checked_sub(other.0).map(TickDelta)
    }
}

impl core::ops::Add<TickDelta> for Tick {
    type Output = Tick;

    /// Panics on overflow in debug mode.
    #[inline]
    fn add(self, rhs: TickDelta) -> Tick {
        self.checked_add(rhs).expect("Tick overflow")
    }
}

impl core::ops::Sub<Tick> for Tick {
    type Output = TickDelta;

    /// Panics if `rhs` > `self` in debug mode.
    #[inline]
    fn sub(self, rhs: Tick) -> TickDelta {
        self.checked_sub(rhs).expect("Tick underflow")
    }
}

impl core::ops::Add<TickDelta> for TickDelta {
    type Output = TickDelta;

    #[inline]
    fn add(self, rhs: TickDelta) -> TickDelta {
        self.checked_add(rhs).expect("TickDelta overflow")
    }
}

impl core::ops::Sub<TickDelta> for TickDelta {
    type Output = TickDelta;

    #[inline]
    fn sub(self, rhs: TickDelta) -> TickDelta {
        self.checked_sub(rhs).expect("TickDelta underflow")
    }
}

impl core::ops::AddAssign<TickDelta> for Tick {
    #[inline]
    fn add_assign(&mut self, rhs: TickDelta) {
        *self = *self + rhs;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tick_add_delta() {
        let t = Tick(100);
        let d = TickDelta(50);
        assert_eq!(t + d, Tick(150));
    }

    #[test]
    fn tick_sub_tick() {
        let a = Tick(200);
        let b = Tick(50);
        assert_eq!(a - b, TickDelta(150));
    }

    #[test]
    fn tick_add_assign() {
        let mut t = Tick(10);
        t += TickDelta(5);
        assert_eq!(t, Tick(15));
    }

    #[test]
    fn tick_ordering() {
        assert!(Tick(1) < Tick(2));
        assert!(Tick(100) > Tick(0));
        assert_eq!(Tick(42), Tick(42));
    }

    #[test]
    fn tick_checked_add_overflow() {
        let t = Tick(u64::MAX);
        assert_eq!(t.checked_add(TickDelta(1)), None);
    }

    #[test]
    fn tick_checked_sub_underflow() {
        let t = Tick(5);
        assert_eq!(t.checked_sub(Tick(10)), None);
    }

    #[test]
    #[should_panic(expected = "Tick overflow")]
    fn tick_add_overflow_panics() {
        let _ = Tick(u64::MAX) + TickDelta(1);
    }

    #[test]
    #[should_panic(expected = "Tick underflow")]
    fn tick_sub_underflow_panics() {
        let _ = Tick(0) - Tick(1);
    }

    #[test]
    #[should_panic(expected = "Tick overflow")]
    fn tick_add_assign_overflow_panics() {
        let mut t = Tick(u64::MAX);
        t += TickDelta(1);
    }

    #[test]
    fn tick_advance_one() {
        let mut t = Tick(100);
        t.advance_one();
        assert_eq!(t, Tick(101));
    }

    #[test]
    fn tick_advance_one_wraps() {
        let mut t = Tick(u64::MAX);
        t.advance_one();
        assert_eq!(t, Tick(0));
    }

    #[test]
    fn tick_delta_arithmetic() {
        assert_eq!(TickDelta(10) + TickDelta(20), TickDelta(30));
        assert_eq!(TickDelta(30) - TickDelta(10), TickDelta(20));
    }

    #[test]
    fn tick_zero_constants() {
        assert_eq!(Tick::ZERO, Tick(0));
        assert_eq!(TickDelta::ZERO, TickDelta(0));
    }

    #[test]
    fn tick_default() {
        assert_eq!(Tick::default(), Tick::ZERO);
        assert_eq!(TickDelta::default(), TickDelta::ZERO);
    }
}

#[cfg(test)]
mod proptests {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn tick_add_sub_roundtrip(base in 0..u64::MAX / 2, delta in 0..u64::MAX / 2) {
            let t = Tick(base);
            let d = TickDelta(delta);
            let result = t + d;
            prop_assert_eq!(result - t, d);
        }

        #[test]
        fn tick_ordering_consistent(a in any::<u64>(), b in any::<u64>()) {
            prop_assert_eq!(Tick(a) < Tick(b), a < b);
            prop_assert_eq!(Tick(a) == Tick(b), a == b);
        }

        #[test]
        fn tick_checked_add_never_wraps(base in any::<u64>(), delta in any::<u64>()) {
            let result = Tick(base).checked_add(TickDelta(delta));
            match base.checked_add(delta) {
                Some(expected) => prop_assert_eq!(result, Some(Tick(expected))),
                None => prop_assert_eq!(result, None),
            }
        }
    }
}
