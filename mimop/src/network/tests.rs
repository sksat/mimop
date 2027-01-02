use super::*;
use crate::board::Board;
use crate::board::{BoardDebug, LoadResult, Registers};
use crate::board_io::InputCapabilities;
use crate::board_io::{BoardInput, BoardSignals};
use crate::state::{RestoreState, SaveState, StateError};
use crate::time::Tick;
use proptest::prelude::*;
use std::{cell::RefCell, rc::Rc};

/// (board, tick, pin 0, pin 1) as an instruction samples them.
type Log = Rc<RefCell<Vec<(u64, [bool; 2])>>>;
/// Every level that the wires bring to the pins.
type Driven = Rc<RefCell<Vec<(u8, Option<bool>)>>>;

/// A board whose instructions take the given numbers of ticks. At the end of an
/// instruction it may change what it does to its pins.
struct Scripted {
    hz: u64,
    steps: Vec<u64>,
    writes: Vec<(u64, u8, PadDrive)>,
    /// Pin 1 follows pin 0, one instruction later.
    follow: bool,
    tick: u64,
    count: usize,
    pads: [PadDrive; 2],
    input: [Option<bool>; 2],
    log: Log,
    driven: Driven,
    halt_at: u64,
}
impl Scripted {
    fn levels(&self) -> [bool; 2] {
        [0, 1].map(|i| match self.pads[i] {
            PadDrive::High => true,
            PadDrive::Low => false,
            pad => self.input[i].unwrap_or(pad == PadDrive::PullUp),
        })
    }
}
impl BoardSignals for Scripted {
    fn pad_drive(&self, pin: u8) -> PadDrive {
        self.pads[usize::from(pin)]
    }
}
impl BoardInput for Scripted {
    fn input_capabilities(&self) -> InputCapabilities {
        InputCapabilities {
            gpio_drive_mask: 3,
            ..Default::default()
        }
    }
    fn drive_gpio(&mut self, pin: u8, level: Option<bool>) -> Result<(), InputError> {
        self.input[usize::from(pin)] = level;
        self.driven.borrow_mut().push((pin, level));
        Ok(())
    }
}
impl BoardDebug for Scripted {
    fn cpu_registers(&self) -> Box<dyn Registers> {
        unimplemented!()
    }
    fn read_memory(&self, _: u64, _: crate::assert_dsl::MemWidth) -> Option<u64> {
        None
    }
}
impl SaveState for Scripted {
    fn save_state_with(&self, _: crate::state::StateCodec) -> Result<Vec<u8>, StateError> {
        unimplemented!()
    }
    fn restore_state(&mut self, _: &[u8]) -> Result<(), StateError> {
        unimplemented!()
    }
}
impl RestoreState for Scripted {
    fn validate_restored(&self) -> Result<(), StateError> {
        Ok(())
    }
    fn rebuild_caches(&mut self) {}
}
impl Board for Scripted {
    fn load_elf(&mut self, _: &[u8]) -> Result<LoadResult, String> {
        unimplemented!()
    }
    fn step_one(&mut self) -> bool {
        let levels = self.levels();
        self.log.borrow_mut().push((self.tick, levels));
        if self.follow {
            self.pads[1] = PadDrive::output(levels[0]);
        }
        self.tick += self.steps[self.count % self.steps.len()];
        self.count += 1;
        while let Some(&(at, pin, drive)) = self.writes.first()
            && at <= self.tick
        {
            self.pads[usize::from(pin)] = drive;
            self.writes.remove(0);
        }
        true
    }
    fn run_until(&mut self, limit: Tick) {
        while self.tick < limit.0 && !self.is_halted() {
            self.step_one();
        }
    }
    fn is_halted(&self) -> bool {
        self.tick >= self.halt_at
    }
    fn halt_reason(&self) -> Option<&str> {
        self.is_halted().then_some("stopped by the script")
    }
    fn current_tick(&self) -> Tick {
        Tick(self.tick)
    }
    fn sys_clk_hz(&self) -> u64 {
        self.hz
    }
    fn debug_summary(&self) -> String {
        String::new()
    }
}

#[derive(Clone, Debug)]
struct Script {
    hz: u64,
    steps: Vec<u64>,
    writes: Vec<(u64, u8, PadDrive)>,
    follow: bool,
    driven: Driven,
}
impl Script {
    fn new(hz: u64, steps: &[u64]) -> Self {
        Self {
            hz,
            steps: steps.to_vec(),
            writes: vec![],
            follow: false,
            driven: Driven::default(),
        }
    }
    fn write(mut self, tick: u64, pin: u8, drive: PadDrive) -> Self {
        self.writes.push((tick, pin, drive));
        self
    }
    fn add(&self, network: &mut Network, id: &str) -> Log {
        self.add_halting(network, id, u64::MAX)
    }
    fn add_halting(&self, network: &mut Network, id: &str, halt_at: u64) -> Log {
        let log = Log::default();
        let (script, shared) = (self.clone(), log.clone());
        let mut boards = crate::BoardRegistry::new();
        boards.register("scripted", move || Scripted {
            hz: script.hz,
            steps: script.steps.clone(),
            writes: script.writes.clone(),
            follow: script.follow,
            tick: 0,
            count: 0,
            pads: [PadDrive::Floating; 2],
            input: [None; 2],
            log: shared.clone(),
            driven: script.driven.clone(),
            halt_at,
        });
        network.add(id, boards.create("scripted").unwrap()).unwrap();
        log
    }
}
/// The ticks at which an instruction saw a new level on pin 0.
fn changes(log: &Log) -> Vec<(u64, bool)> {
    let mut last = None;
    log.borrow()
        .iter()
        .filter(|(_, pins)| last.replace(pins[0]) != Some(pins[0]))
        .map(|&(tick, pins)| (tick, pins[0]))
        .collect()
}
const NS: Duration = Duration::from_nanos(1);

#[test]
fn a_change_is_seen_at_the_next_boundary_of_the_other_board() {
    let mut network = Network::new();
    // Three ticks of 10 ns per instruction: the writes end at 30, 60 and 120 ns.
    Script::new(100_000_000, &[3])
        .write(3, 0, PadDrive::High)
        .write(6, 0, PadDrive::Low)
        .write(12, 0, PadDrive::High)
        .add(&mut network, "a");
    // Boundaries every 40 ns.
    let b = Script::new(50_000_000, &[2]).add(&mut network, "b");
    // Boundaries every 30 ns. A change at the time of a boundary is seen there.
    let c = Script::new(1_000_000_000, &[30]).add(&mut network, "c");
    network
        .connect(&[("a", "GP0"), ("b", "GP0"), ("c", "GP0")])
        .unwrap();
    network.run_for(200 * NS).unwrap();
    assert_eq!(changes(&b), [(0, false), (2, true), (4, false), (6, true)]);
    assert_eq!(
        changes(&c),
        [(0, false), (30, true), (60, false), (120, true)]
    );
    assert!(network.time() >= 200 * NS);
}

#[test]
fn a_level_goes_around_a_loop_one_instruction_at_a_time() {
    let mut network = Network::new();
    let mut follow = Script::new(1_000_000_000, &[10]);
    follow.follow = true;
    let a = follow.add(&mut network, "a");
    let b = follow.add(&mut network, "b");
    network.connect(&[("a", "GP1"), ("b", "GP0")]).unwrap();
    network.connect(&[("b", "GP1"), ("a", "GP0")]).unwrap();
    network
        .input(
            "a",
            Action::Gpio {
                pin: PinRef::Name("GP0".into()),
                level: Level::High,
            },
        )
        .unwrap();
    network.run_for(100 * NS).unwrap();
    // Two values circulate: the high of the host, and the low that b saw first.
    let toggles = |first| (0..10).map(move |i| (10 * i, (i % 2 == 0) == first));
    assert!(changes(&a).into_iter().eq(toggles(true)));
    assert!(changes(&b).into_iter().eq(toggles(false)));
    let conflicts = network.take_conflicts();
    assert_eq!(conflicts.len(), 5);
    assert_eq!(conflicts[1].at, 30 * NS);
    assert_eq!(conflicts[0].pins, ["b.GP1", "a.GP0"]);
}

#[test]
fn pull_resistors_reach_the_other_board() {
    for (a, b, level) in [
        (PadDrive::PullUp, PadDrive::Floating, true),
        (PadDrive::PullDown, PadDrive::Floating, false),
        (PadDrive::PullUp, PadDrive::Low, false),
        (PadDrive::PullDown, PadDrive::High, true),
    ] {
        let mut network = Network::new();
        let open = Script::new(1_000_000_000, &[1]);
        let logs = [
            open.clone().write(1, 0, a).add(&mut network, "a"),
            open.write(1, 0, b).add(&mut network, "b"),
        ];
        network.connect(&[("a", "GP0"), ("b", "GP0")]).unwrap();
        network.run_for(5 * NS).unwrap();
        for log in logs {
            assert_eq!(log.borrow().last().unwrap().1[0], level, "{a:?} {b:?}");
        }
        assert!(network.take_conflicts().is_empty());
    }
}

#[test]
fn changes_at_one_moment_act_together() {
    for order in [[0, 1], [1, 0]] {
        let mut network = Network::new();
        for i in order {
            let drive = [PadDrive::High, PadDrive::Low][i];
            Script::new(1_000_000_000, &[1])
                .write(5, 0, drive)
                .add(&mut network, ["a", "b"][i]);
        }
        let c = Script::new(1_000_000_000, &[1]);
        c.add(&mut network, "c");
        network
            .connect(&[("a", "GP0"), ("b", "GP0"), ("c", "GP0")])
            .unwrap();
        network.run_for(10 * NS).unwrap();
        assert_eq!(*c.driven.borrow(), [(0, Some(false))], "{order:?}");
    }
}

#[test]
fn a_run_counts_from_the_end_of_the_last() {
    for pieces in [&[15][..], &[5, 5, 5], &[14, 1]] {
        let mut network = Network::new();
        let log = Script::new(1_000_000_000, &[10]).add(&mut network, "a");
        for &piece in pieces {
            network.run_for(piece * NS).unwrap();
        }
        assert_eq!(log.borrow().len(), 2, "{pieces:?}");
    }
    let mut network = Network::new();
    let log = Script::new(1_000_000_000, &[10]).add(&mut network, "a");
    network.step().unwrap();
    network.run_for(10 * NS).unwrap();
    assert_eq!(log.borrow().len(), 2);
}

#[test]
fn topology_errors() {
    let mut network = Network::new();
    let script = Script::new(1, &[1]);
    script.add(&mut network, "a");
    script.add(&mut network, "b");
    let error = |network: &mut Network, pins: &[(&str, &str)]| {
        network.connect(pins).unwrap_err().to_string()
    };
    for (pins, message) in [
        (&[("a", "GP0")][..], "a wire needs at least two pins"),
        (&[("a", "GP0"), ("c", "GP0")], "no board named \"c\""),
        (&[("a", "GP0"), ("b", "LED")], "b: no pin named \"LED\""),
        (&[("a", "GP0"), ("b", "GP9")], "b.GP9 cannot be wired"),
        (&[("a", "GP0"), ("a", "GP0")], "a.GP0 is already wired"),
    ] {
        assert_eq!(error(&mut network, pins), message);
    }
    network.connect(&[("a", "GP0"), ("b", "GP0")]).unwrap();
    assert_eq!(
        error(&mut network, &[("b", "GP0"), ("b", "GP1")]),
        "b.GP0 is already wired"
    );
}

#[test]
fn a_halted_board_stops_the_run() {
    let mut network = Network::new();
    let script = Script::new(1_000_000_000, &[1]);
    script.add(&mut network, "a");
    script.add_halting(&mut network, "b", 7);
    let error = network.run_for(100 * NS).unwrap_err().to_string();
    assert!(error.starts_with("b: board halted at Tick(7)"), "{error}");
    assert_eq!(network.time(), 7 * NS);
}

fn script() -> impl Strategy<Value = Script> {
    let drive = prop_oneof![
        Just(PadDrive::Floating),
        Just(PadDrive::PullUp),
        Just(PadDrive::Low),
        Just(PadDrive::High)
    ];
    (
        prop_oneof![Just(16_000_000), Just(125_000_000), Just(133_333_333)],
        prop::collection::vec(1u64..5, 1..4),
        prop::collection::vec((1u64..20, 0u8..2, drive), 0..8),
        any::<bool>(),
    )
        .prop_map(|(hz, steps, gaps, follow)| {
            let mut at = 0;
            let writes = gaps
                .into_iter()
                .map(|(gap, pin, drive)| {
                    at += gap;
                    (at, pin, drive)
                })
                .collect();
            Script {
                hz,
                steps,
                writes,
                follow,
                driven: Driven::default(),
            }
        })
}
proptest! {
    /// Neither the order of the boards nor the length of each run shows in what they see.
    #[test]
    fn order_and_run_length_do_not_matter(
        scripts in prop::collection::vec(script(), 3),
        pieces in prop::collection::vec(1u32..300, 1..10),
    ) {
        let run = |order: [usize; 3], pieces: &[u32]| {
            let mut network = Network::new();
            let mut logs = vec![Log::default(); 3];
            for i in order {
                logs[i] = scripts[i].add(&mut network, ["a", "b", "c"][i]);
            }
            network.connect(&[("a", "GP0"), ("b", "GP1")]).unwrap();
            network.connect(&[("c", "GP1"), ("b", "GP0"), ("a", "GP1")]).unwrap();
            for &piece in pieces {
                network.run_for(piece * NS).unwrap();
            }
            logs.iter().map(|log| log.borrow().clone()).collect::<Vec<_>>()
        };
        let total = pieces.iter().sum();
        let expected = run([0, 1, 2], &[total]);
        let other = run([2, 0, 1], &pieces);
        for (a, b) in expected.iter().zip(&other) {
            prop_assert_eq!(a, b);
        }
    }
}
