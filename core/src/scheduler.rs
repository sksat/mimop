use crate::time::Tick;

/// SoC-agnostic subsystem identity for deterministic tie-breaking.
/// Lower value = higher priority (executed first at the same tick).
///
/// Each SoC defines its own constants (e.g., RP2040 uses 0=CPU0, 1=CPU1, ...).
/// The inner field is private to prevent arbitrary construction; use
/// `SubsystemKey::new()` or SoC-defined constants.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SubsystemKey(u8);

impl SubsystemKey {
    /// Create a new subsystem key with the given priority value.
    /// Lower values have higher priority (executed first at the same tick).
    pub const fn new(priority: u8) -> Self {
        Self(priority)
    }
}

/// Find the earliest due subsystem from a list of (key, next_due) pairs.
/// Returns `(SubsystemKey, Tick)` for the winner, or `None` if all are idle.
/// Tie-breaking: lowest `SubsystemKey` wins (deterministic).
pub fn find_earliest_due(
    candidates: &[(SubsystemKey, Option<Tick>)],
) -> Option<(SubsystemKey, Tick)> {
    let mut best: Option<(SubsystemKey, Tick)> = None;
    for &(id, due) in candidates {
        if let Some(tick) = due {
            match best {
                None => best = Some((id, tick)),
                Some((best_id, best_tick)) => {
                    if tick < best_tick || (tick == best_tick && id < best_id) {
                        best = Some((id, tick));
                    }
                }
            }
        }
    }
    best
}

/// Trait for subsystems that participate in the global scheduler.
///
/// Each subsystem reports its next due tick and is stepped when that tick arrives.
/// PIO blocks handle their internal multi-SM batch processing inside `step()`,
/// committing GPIO atomically after all state machines complete. The global
/// scheduler treats each PIO block as a single subsystem — no trait changes needed.
pub trait Subsystem {
    /// Returns the next tick at which this subsystem needs execution,
    /// or `None` if idle/suspended.
    fn next_due(&self) -> Option<Tick>;

    /// Advance the subsystem to the given tick.
    /// Called only when `tick >= self.next_due()`.
    fn step(&mut self, tick: Tick);
}

struct SubsystemEntry {
    id: SubsystemKey,
    subsystem: Box<dyn Subsystem>,
}

/// Global scheduler that dispatches subsystems in virtual-time order.
/// Tie-breaking uses `SubsystemKey` ordering (lower = higher priority).
pub struct GlobalScheduler {
    current_tick: Tick,
    subsystems: Vec<SubsystemEntry>,
}

impl GlobalScheduler {
    pub fn new() -> Self {
        Self {
            current_tick: Tick::ZERO,
            subsystems: Vec::new(),
        }
    }

    pub fn current_tick(&self) -> Tick {
        self.current_tick
    }

    /// Register a subsystem. Panics if a subsystem with the same ID already exists.
    pub fn register(&mut self, id: SubsystemKey, subsystem: Box<dyn Subsystem>) {
        assert!(
            !self.subsystems.iter().any(|e| e.id == id),
            "duplicate SubsystemKey: {:?}",
            id
        );
        self.subsystems.push(SubsystemEntry { id, subsystem });
        // Keep sorted by ID for deterministic iteration
        self.subsystems.sort_by_key(|e| e.id);
    }

    /// Advance time to the next event: find the earliest due subsystem,
    /// step it, and return the new current tick.
    /// Returns `None` if all subsystems are idle.
    pub fn step_one(&mut self) -> Option<Tick> {
        let candidates: Vec<(SubsystemKey, Option<Tick>)> = self
            .subsystems
            .iter()
            .map(|e| (e.id, e.subsystem.next_due()))
            .collect();

        let (winner_id, tick) = find_earliest_due(&candidates)?;
        self.current_tick = tick;

        let entry = self
            .subsystems
            .iter_mut()
            .find(|e| e.id == winner_id)
            .unwrap();
        entry.subsystem.step(tick);
        Some(tick)
    }

    /// Run until `limit` tick (inclusive), executing all due subsystems.
    /// Stops when no subsystem has a due time <= `limit`.
    pub fn run_until(&mut self, limit: Tick) {
        loop {
            // Peek at the next due tick without stepping
            let next = self
                .subsystems
                .iter()
                .filter_map(|e| e.subsystem.next_due())
                .min();

            match next {
                Some(tick) if tick <= limit => {
                    self.step_one();
                }
                _ => break,
            }
        }
    }
}

impl Default for GlobalScheduler {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    // Test-local subsystem keys (mimic RP2040 ordering for existing tests)
    const CPU0: SubsystemKey = SubsystemKey::new(0);
    const DMA: SubsystemKey = SubsystemKey::new(2);
    const TIMER: SubsystemKey = SubsystemKey::new(5);
    const UART0: SubsystemKey = SubsystemKey::new(6);

    /// A mock subsystem that fires at predefined ticks.
    struct MockSubsystem {
        schedule: Vec<Tick>,
        cursor: usize,
        log: Rc<RefCell<Vec<(SubsystemKey, Tick)>>>,
        id: SubsystemKey,
    }

    impl MockSubsystem {
        fn new(
            id: SubsystemKey,
            schedule: Vec<Tick>,
            log: Rc<RefCell<Vec<(SubsystemKey, Tick)>>>,
        ) -> Self {
            Self {
                schedule,
                cursor: 0,
                log,
                id,
            }
        }
    }

    impl Subsystem for MockSubsystem {
        fn next_due(&self) -> Option<Tick> {
            self.schedule.get(self.cursor).copied()
        }

        fn step(&mut self, tick: Tick) {
            self.log.borrow_mut().push((self.id, tick));
            self.cursor += 1;
        }
    }

    #[test]
    fn find_earliest_due_picks_minimum_tick() {
        let candidates = vec![
            (CPU0, Some(Tick(20))),
            (TIMER, Some(Tick(10))),
            (UART0, None),
        ];
        assert_eq!(find_earliest_due(&candidates), Some((TIMER, Tick(10))));
    }

    #[test]
    fn find_earliest_due_tiebreak_by_id() {
        let candidates = vec![(DMA, Some(Tick(10))), (CPU0, Some(Tick(10)))];
        assert_eq!(find_earliest_due(&candidates), Some((CPU0, Tick(10))));
    }

    #[test]
    fn find_earliest_due_all_idle() {
        let candidates = vec![(CPU0, None), (TIMER, None)];
        assert_eq!(find_earliest_due(&candidates), None);
    }

    #[test]
    fn find_earliest_due_empty() {
        assert_eq!(find_earliest_due(&[]), None);
    }

    #[test]
    fn scheduler_picks_earliest_due() {
        let log = Rc::new(RefCell::new(Vec::new()));
        let mut sched = GlobalScheduler::new();

        sched.register(
            CPU0,
            Box::new(MockSubsystem::new(CPU0, vec![Tick(20)], log.clone())),
        );
        sched.register(
            TIMER,
            Box::new(MockSubsystem::new(TIMER, vec![Tick(10)], log.clone())),
        );

        let tick = sched.step_one().unwrap();
        assert_eq!(tick, Tick(10));
        assert_eq!(log.borrow()[0], (TIMER, Tick(10)));
    }

    #[test]
    fn scheduler_tiebreak_by_subsystem_key() {
        let log = Rc::new(RefCell::new(Vec::new()));
        let mut sched = GlobalScheduler::new();

        // Both due at tick 10, CPU0 should go first (lower key)
        sched.register(
            DMA,
            Box::new(MockSubsystem::new(DMA, vec![Tick(10)], log.clone())),
        );
        sched.register(
            CPU0,
            Box::new(MockSubsystem::new(CPU0, vec![Tick(10)], log.clone())),
        );

        sched.step_one();
        sched.step_one();

        let log = log.borrow();
        assert_eq!(log[0].0, CPU0); // CPU0 first
        assert_eq!(log[1].0, DMA); // DMA second
    }

    #[test]
    fn scheduler_run_until_respects_limit() {
        let log = Rc::new(RefCell::new(Vec::new()));
        let mut sched = GlobalScheduler::new();

        sched.register(
            CPU0,
            Box::new(MockSubsystem::new(
                CPU0,
                vec![Tick(10), Tick(20), Tick(30), Tick(40)],
                log.clone(),
            )),
        );

        sched.run_until(Tick(25));

        let log = log.borrow();
        assert_eq!(log.len(), 2);
        assert_eq!(log[0].1, Tick(10));
        assert_eq!(log[1].1, Tick(20));
    }

    #[test]
    fn scheduler_all_idle_returns_none() {
        let log = Rc::new(RefCell::new(Vec::new()));
        let mut sched = GlobalScheduler::new();

        sched.register(
            CPU0,
            Box::new(MockSubsystem::new(CPU0, vec![], log.clone())),
        );

        assert_eq!(sched.step_one(), None);
    }

    #[test]
    fn scheduler_monotonic_time() {
        let log = Rc::new(RefCell::new(Vec::new()));
        let mut sched = GlobalScheduler::new();

        sched.register(
            CPU0,
            Box::new(MockSubsystem::new(
                CPU0,
                vec![Tick(5), Tick(15), Tick(25)],
                log.clone(),
            )),
        );
        sched.register(
            TIMER,
            Box::new(MockSubsystem::new(
                TIMER,
                vec![Tick(10), Tick(20)],
                log.clone(),
            )),
        );

        sched.run_until(Tick(100));

        let log = log.borrow();
        for window in log.windows(2) {
            assert!(window[0].1 <= window[1].1);
        }
        assert_eq!(log.len(), 5);
    }

    #[test]
    #[should_panic(expected = "duplicate SubsystemKey")]
    fn scheduler_rejects_duplicate_id() {
        let log = Rc::new(RefCell::new(Vec::new()));
        let mut sched = GlobalScheduler::new();

        sched.register(
            CPU0,
            Box::new(MockSubsystem::new(CPU0, vec![], log.clone())),
        );
        sched.register(
            CPU0,
            Box::new(MockSubsystem::new(CPU0, vec![], log.clone())),
        );
    }
}
