use super::{Tim, TimInstance, reg::*};
use mimop::time::Tick;

const CCDS: u32 = 1 << 3;
const UDE_SHIFT: u32 = 8;
/// Update request mask.
pub const UP: u8 = 1;
/// Capture/compare channel 1 request mask.
pub const CC1: u8 = 2;
/// Capture/compare channel 2 request mask.
pub const CC2: u8 = 4;
/// Capture/compare channel 3 request mask.
pub const CC3: u8 = 8;
/// Capture/compare channel 4 request mask.
pub const CC4: u8 = 16;

/// Commutation request.
pub const COM: u8 = 32;
/// Trigger request.
pub const TRIG: u8 = 64;
const CONTROL: u32 = (COM | TRIG) as u32;
const UPDATE: u32 = UP as u32;
const COMPARE: u32 = (CC1 | CC2 | CC3 | CC4) as u32;

impl<I: TimInstance> Tim<I> {
    /// Earliest interrupt, stop or DMA event, including requests with sticky SR.
    pub fn next_event_with_dma(&self) -> Option<Tick> {
        match self.dma_events() {
            0 => self.next_event(),
            mask => self.event_deadline(mask),
        }
    }

    /// Enabled UDE and CC1DE..CC4DE requests in UIF and CCxIF positions.
    /// Writes store masked values, so the scheduler path skips the capability lookup.
    pub fn dma_requests(&self) -> u32 {
        (self.get(DIER) >> UDE_SHIFT) & (UPDATE | COMPARE | CONTROL)
    }

    /// Events needed by the scheduler. CR2.CCDS moves CCx requests to update (RM0351).
    pub fn dma_events(&self) -> u32 {
        let mask = self.dma_requests();
        if mask & COMPARE != 0 && self.get(CR2) & CCDS != 0 {
            UPDATE | (mask & CONTROL)
        } else {
            mask
        }
    }

    /// DMA pulses for newly fired UIF and CCxIF events, independent of sticky SR bits.
    pub fn dma_pulses(&self, flags: u32) -> u8 {
        let mask = if self.get(CR2) & CCDS == 0 {
            flags
        } else if flags & UPDATE != 0 {
            UPDATE | COMPARE
        } else {
            0
        };
        ((mask | (flags & CONTROL)) & self.dma_requests()) as u8
    }

    /// UDIS and URS suppress software update requests but leave CCxG unaffected (RM0351).
    pub fn egr_dma_pulses(&self, written: u32) -> u8 {
        const UDIS: u32 = 1 << 1;
        const URS: u32 = 1 << 2;
        let flags = if self.get(CR1) & (UDIS | URS) == 0 {
            UPDATE | COMPARE
        } else {
            COMPARE
        };
        self.dma_pulses(written & self.mask(EGR) & (flags | CONTROL))
    }
}

/// Pulses remain visible to every DMA controller until the service pass ends.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(
    transparent,
    bound(
        serialize = "[u8; N]: serde::Serialize",
        deserialize = "[u8; N]: serde::Deserialize<'de>"
    )
)]
pub struct TimDmaRequests<const N: usize>([u8; N]);

impl<const N: usize> Default for TimDmaRequests<N> {
    fn default() -> Self {
        Self([0; N])
    }
}

impl<const N: usize> TimDmaRequests<N> {
    /// Preserve lazy synchronization when no request is enabled.
    pub fn sync<I: TimInstance>(&mut self, i: usize, t: &mut Tim<I>, now: Tick) -> bool {
        if t.dma_requests() == 0 {
            return t.sync(now);
        }
        let flags = t.sync_events(now);
        self.latch(i, t.dma_pulses(flags));
        flags != 0
    }

    /// A trigger subscriber and DMA must see the same fresh event flags.
    pub fn sync_edges<I: TimInstance>(
        &mut self,
        i: usize,
        t: &mut Tim<I>,
        now: Tick,
    ) -> (bool, super::trgo::Edges) {
        let (flags, edges) = t.sync_edges(now);
        self.latch(i, t.dma_pulses(flags));
        (flags != 0, edges)
    }

    /// EGR generates requests from the written lanes, independently of SR.
    pub fn write<I: TimInstance>(
        &mut self,
        i: usize,
        t: &mut Tim<I>,
        offset: u32,
        value: u32,
        lanes: u32,
        now: Tick,
    ) -> Option<&'static str> {
        let reason = t.write(offset, value, lanes, now);
        if offset == EGR && t.dma_requests() != 0 {
            self.latch(i, t.egr_dma_pulses(value & lanes));
        }
        reason
    }

    /// One TI edge may capture on both the direct and indirect channels.
    pub fn capture<I: TimInstance>(
        &mut self,
        i: usize,
        t: &mut Tim<I>,
        source: usize,
        level: bool,
        now: Tick,
    ) -> u8 {
        let saved = t.get(SR);
        let transient = CONTROL | UPDATE | (u32::from(t.compare_mask) << 1);
        t.set(SR, saved & !transient);
        let captured = t.capture_events(source, level, now);
        let flags = (t.get(SR) & transient) | (u32::from(captured) << 1);
        t.set(SR, t.get(SR) | saved);
        self.latch(i, t.dma_pulses(flags));
        captured
    }

    /// Software and external events can arrive outside a scheduled service pass.
    pub fn deadline(&self, now: Tick) -> Option<Tick> {
        if self.pending() {
            now.0.checked_add(1).map(Tick)
        } else {
            None
        }
    }

    /// A pulse may outlive its DIER enable, but must identify an implemented source.
    pub fn valid_for<I: TimInstance>(&self, ids: [I; N]) -> bool {
        self.0.iter().zip(ids).all(|(&r, id)| {
            r == 0
                || (id.dma_supported()
                    && u32::from(r)
                        & !((id.capabilities().dier >> 8) & (UPDATE | COMPARE | CONTROL))
                        == 0)
        })
    }

    /// Accumulate simultaneous request sources for one timer.
    pub fn latch(&mut self, i: usize, mask: u8) {
        self.0[i] |= mask;
    }

    /// Pending pulses need a service pass even if no channel accepts them.
    pub fn pending(&self) -> bool {
        self.0 != [0; N]
    }

    /// Whether any selected source on this timer has fired.
    pub fn is_requested(&self, i: usize, mask: u8) -> bool {
        self.0[i] & mask != 0
    }

    /// Discard pulses on peripheral reset.
    pub fn reset(&mut self, i: usize) {
        self.0[i] = 0;
    }

    /// Expire all pulses after DMA service.
    pub fn clear(&mut self) {
        self.0 = [0; N];
    }

    /// Saved pulses may only identify update and capture/compare sources.
    pub fn is_valid(&self) -> bool {
        self.0
            .iter()
            .all(|r| r & !((UPDATE | COMPARE | CONTROL) as u8) == 0)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{TestTimId, Tim, reg};

    #[test]
    fn update_only_ignores_interrupt_and_trigger_enables() {
        let mut tim = Tim::new(TestTimId::Two);
        tim.set(reg::DIER, 0x411f);
        assert_eq!(tim.dma_requests(), 1);
        assert_eq!(tim.dma_events(), 1);
        assert_eq!(tim.dma_pulses(1), 1);
        assert_eq!(tim.dma_pulses(0x1e), 0);
    }

    #[test]
    fn compare_requests_follow_their_own_flags() {
        let mut tim = Tim::new(TestTimId::Two);
        for channel in 1..=4 {
            let flag = 1 << channel;
            tim.set(reg::DIER, flag << 8);
            assert_eq!(tim.dma_requests(), flag);
            assert_eq!(tim.dma_events(), flag);
            assert_eq!(tim.dma_pulses(1), 0);
            assert_eq!(tim.dma_pulses(0x1f ^ flag), 0);
            assert_eq!(tim.dma_pulses(flag), flag as u8);
        }
    }

    #[test]
    fn ccds_schedules_only_update_and_pulses_all_enabled_requests() {
        let mut tim = Tim::new(TestTimId::Two);
        tim.set(reg::CR2, 1 << 3);
        assert_eq!(tim.dma_events(), 0);
        for mask in [0x12, 0x13] {
            tim.set(reg::DIER, mask << 8);
            assert_eq!(tim.dma_requests(), mask);
            assert_eq!(tim.dma_events(), 1);
            assert_eq!(tim.dma_pulses(0x1e), 0);
            assert_eq!(tim.dma_pulses(1), mask as u8);
        }
    }

    #[test]
    fn udis_and_urs_suppress_only_software_update() {
        let mut tim = Tim::new(TestTimId::Two);
        tim.set(reg::DIER, 0x300);
        assert_eq!(tim.egr_dma_pulses(3), 3);
        for cr1 in [1 << 1, 1 << 2] {
            tim.set(reg::CR1, cr1);
            assert_eq!(tim.egr_dma_pulses(3), 2);
        }
    }

    #[test]
    fn pulses_accumulate_until_reset_or_service() {
        let mut requests = super::TimDmaRequests::<2>::default();
        requests.latch(0, 1);
        requests.latch(0, 4);
        requests.latch(1, 2);
        assert!(requests.is_requested(0, 1));
        assert!(requests.is_requested(0, 4));
        assert!(!requests.is_requested(0, 2));
        requests.reset(0);
        assert!(!requests.is_requested(0, 5));
        assert!(requests.pending());
        requests.clear();
        assert!(!requests.pending());
    }
}
