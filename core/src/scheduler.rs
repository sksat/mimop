use crate::time::Tick;

/// Subsystem identity for deterministic tie-breaking.
/// Lower value = higher priority (executed first at the same tick).
/// Order follows DESIGN.md: CPU0 → CPU1 → DMA → PIO0 → PIO1 → Timer → UART0 → UART1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum SubsystemId {
    Cpu0 = 0,
    Cpu1 = 1,
    Dma = 2,
    Pio0 = 3,
    Pio1 = 4,
    Timer = 5,
    Uart0 = 6,
    Uart1 = 7,
}

/// Find the earliest due subsystem from a list of (id, next_due) pairs.
/// Returns `(SubsystemId, Tick)` for the winner, or `None` if all are idle.
/// Tie-breaking: lowest `SubsystemId` wins (deterministic).
pub fn find_earliest_due(candidates: &[(SubsystemId, Option<Tick>)]) -> Option<(SubsystemId, Tick)> {
    let mut best: Option<(SubsystemId, Tick)> = None;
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
    id: SubsystemId,
    subsystem: Box<dyn Subsystem>,
}

/// Global scheduler that dispatches subsystems in virtual-time order.
/// Tie-breaking uses `SubsystemId` ordering (lower = higher priority).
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
    pub fn register(&mut self, id: SubsystemId, subsystem: Box<dyn Subsystem>) {
        assert!(
            !self.subsystems.iter().any(|e| e.id == id),
            "duplicate SubsystemId: {:?}",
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
        let candidates: Vec<(SubsystemId, Option<Tick>)> = self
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

    /// A mock subsystem that fires at predefined ticks.
    struct MockSubsystem {
        schedule: Vec<Tick>,
        cursor: usize,
        log: Rc<RefCell<Vec<(SubsystemId, Tick)>>>,
        id: SubsystemId,
    }

    impl MockSubsystem {
        fn new(
            id: SubsystemId,
            schedule: Vec<Tick>,
            log: Rc<RefCell<Vec<(SubsystemId, Tick)>>>,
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
            (SubsystemId::Cpu0, Some(Tick(20))),
            (SubsystemId::Timer, Some(Tick(10))),
            (SubsystemId::Uart0, None),
        ];
        assert_eq!(
            find_earliest_due(&candidates),
            Some((SubsystemId::Timer, Tick(10)))
        );
    }

    #[test]
    fn find_earliest_due_tiebreak_by_id() {
        let candidates = vec![
            (SubsystemId::Dma, Some(Tick(10))),
            (SubsystemId::Cpu0, Some(Tick(10))),
        ];
        assert_eq!(
            find_earliest_due(&candidates),
            Some((SubsystemId::Cpu0, Tick(10)))
        );
    }

    #[test]
    fn find_earliest_due_all_idle() {
        let candidates = vec![
            (SubsystemId::Cpu0, None),
            (SubsystemId::Timer, None),
        ];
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
            SubsystemId::Cpu0,
            Box::new(MockSubsystem::new(
                SubsystemId::Cpu0,
                vec![Tick(20)],
                log.clone(),
            )),
        );
        sched.register(
            SubsystemId::Timer,
            Box::new(MockSubsystem::new(
                SubsystemId::Timer,
                vec![Tick(10)],
                log.clone(),
            )),
        );

        let tick = sched.step_one().unwrap();
        assert_eq!(tick, Tick(10));
        assert_eq!(log.borrow()[0], (SubsystemId::Timer, Tick(10)));
    }

    #[test]
    fn scheduler_tiebreak_by_subsystem_id() {
        let log = Rc::new(RefCell::new(Vec::new()));
        let mut sched = GlobalScheduler::new();

        // Both due at tick 10, CPU0 should go first (lower ID)
        sched.register(
            SubsystemId::Dma,
            Box::new(MockSubsystem::new(
                SubsystemId::Dma,
                vec![Tick(10)],
                log.clone(),
            )),
        );
        sched.register(
            SubsystemId::Cpu0,
            Box::new(MockSubsystem::new(
                SubsystemId::Cpu0,
                vec![Tick(10)],
                log.clone(),
            )),
        );

        sched.step_one();
        sched.step_one();

        let log = log.borrow();
        assert_eq!(log[0].0, SubsystemId::Cpu0); // CPU0 first
        assert_eq!(log[1].0, SubsystemId::Dma); // DMA second
    }

    #[test]
    fn scheduler_run_until_respects_limit() {
        let log = Rc::new(RefCell::new(Vec::new()));
        let mut sched = GlobalScheduler::new();

        sched.register(
            SubsystemId::Cpu0,
            Box::new(MockSubsystem::new(
                SubsystemId::Cpu0,
                vec![Tick(10), Tick(20), Tick(30), Tick(40)],
                log.clone(),
            )),
        );

        sched.run_until(Tick(25));

        let log = log.borrow();
        // Only ticks 10 and 20 should have been executed (30 > 25)
        assert_eq!(log.len(), 2);
        assert_eq!(log[0].1, Tick(10));
        assert_eq!(log[1].1, Tick(20));
    }

    #[test]
    fn scheduler_all_idle_returns_none() {
        let log = Rc::new(RefCell::new(Vec::new()));
        let mut sched = GlobalScheduler::new();

        sched.register(
            SubsystemId::Cpu0,
            Box::new(MockSubsystem::new(
                SubsystemId::Cpu0,
                vec![], // no events
                log.clone(),
            )),
        );

        assert_eq!(sched.step_one(), None);
    }

    #[test]
    fn scheduler_monotonic_time() {
        let log = Rc::new(RefCell::new(Vec::new()));
        let mut sched = GlobalScheduler::new();

        sched.register(
            SubsystemId::Cpu0,
            Box::new(MockSubsystem::new(
                SubsystemId::Cpu0,
                vec![Tick(5), Tick(15), Tick(25)],
                log.clone(),
            )),
        );
        sched.register(
            SubsystemId::Timer,
            Box::new(MockSubsystem::new(
                SubsystemId::Timer,
                vec![Tick(10), Tick(20)],
                log.clone(),
            )),
        );

        sched.run_until(Tick(100));

        let log = log.borrow();
        // Verify monotonic time advancement
        for window in log.windows(2) {
            assert!(window[0].1 <= window[1].1);
        }
        assert_eq!(log.len(), 5);
    }

    #[test]
    #[should_panic(expected = "duplicate SubsystemId")]
    fn scheduler_rejects_duplicate_id() {
        let log = Rc::new(RefCell::new(Vec::new()));
        let mut sched = GlobalScheduler::new();

        sched.register(
            SubsystemId::Cpu0,
            Box::new(MockSubsystem::new(
                SubsystemId::Cpu0,
                vec![],
                log.clone(),
            )),
        );
        sched.register(
            SubsystemId::Cpu0,
            Box::new(MockSubsystem::new(
                SubsystemId::Cpu0,
                vec![],
                log.clone(),
            )),
        );
    }
}
