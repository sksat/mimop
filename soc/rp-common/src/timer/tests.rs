use super::*;

type Rp2350 = Timer<150, true>;
type Rp2040 = Timer<125, false>;

const US: u64 = 150;

fn at(us: u64) -> Tick {
    Tick(us * US)
}

fn time(t: &Rp2350, tick: Tick) -> u64 {
    u64::from(t.debug_read(tick, TIMERAWH)) << 32 | u64::from(t.debug_read(tick, TIMERAWL))
}

fn set_time(t: &mut Rp2350, tick: Tick, value: u64) {
    t.write(tick, TIMELW, value as u32);
    t.write(tick, TIMEHW, (value >> 32) as u32);
}

#[test]
fn timelr_latches_timehr_and_raw_reads_do_not() {
    let mut t = Rp2350::new();
    assert_eq!(t.read(at(0x1_0000_0042), TIMELR), 0x42);
    assert_eq!(t.read(at(0x2_0000_0000), TIMERAWH), 2);
    assert_eq!(t.read(at(0x2_0000_0000), TIMEHR), 1);
    // A debugger sees the present value and keeps the latch.
    assert_eq!(t.debug_read(at(0x3_0000_0000), TIMEHR), 3);
    assert_eq!(t.debug_read(at(0x3_0000_0000), TIMELR), 0);
    assert_eq!(t.read(at(0x3_0000_0000), TIMEHR), 1);
}

#[test]
fn an_alarm_matches_after_the_time_wraps() {
    let mut t = Rp2350::new();
    t.write(at(0), INTE, 1);
    set_time(&mut t, at(0), u64::MAX - 1);
    t.write(at(0), ALARM0, 1);
    assert_eq!(t.step(at(2)), 0);
    assert_eq!(t.next_due(at(2)), Some(at(3)));
    assert_eq!(t.step(at(3)), 1);
}

// TIMELW: "writes do not get copied to time until timehw is written".
#[test]
fn timehw_commits_a_time_write() {
    let mut t = Rp2350::new();
    t.write(at(10), TIMELW, 0x9000);
    assert_eq!(time(&t, at(10)), 10);
    t.write(at(20), TIMEHW, 7);
    assert_eq!(time(&t, at(20)), 0x7_0000_9000);
    assert_eq!(time(&t, at(25)), 0x7_0000_9005);
}

// "Once armed, the alarm fires when TIMER_ALARM0 == TIMELR."
#[test]
fn an_alarm_behind_the_counter_waits_for_the_low_word_to_wrap() {
    let mut t = Rp2350::new();
    set_time(&mut t, Tick(0), 0x1_0000_0100);
    t.write(Tick(0), ALARM0, 0xff);
    t.write(Tick(0), ALARM0 + 4, 0x100);
    assert_eq!(t.next_due(Tick(0)), Some(Tick(0)));
    assert_eq!(t.step(Tick(0)), 0);
    assert_eq!(t.read(Tick(0), INTR), 2);
    assert_eq!(t.next_due(Tick(0)), Some(at(0xffff_ffff)));
    assert_eq!(t.step(at(0xffff_fffe)), 0);
    t.write(Tick(0), INTE, 1);
    assert_eq!(t.step(at(0xffff_ffff)), 1);
    assert_eq!(t.read(Tick(0), ARMED), 0);
}

#[test]
fn a_time_write_moves_the_alarms() {
    let mut t = Rp2350::new();
    t.write(Tick(0), ALARM0, 100);
    set_time(&mut t, at(10), 90);
    assert_eq!(t.next_due(at(10)), Some(at(20)));
    set_time(&mut t, at(11), 101);
    assert_eq!(t.next_due(at(11)), Some(at(11 + 0xffff_ffff)));
}

#[test]
fn alarm_registers() {
    let mut t = Rp2350::new();
    t.write(Tick(0), ALARM0, 100);
    t.write(Tick(0), ALARM0 + 4, 50);
    assert_eq!(t.read(Tick(0), ARMED), 3);
    assert_eq!(t.read(Tick(0), ALARM0), 100);
    assert_eq!(t.next_due(Tick(0)), Some(at(50)));
    t.write(Tick(0), ARMED, 2);
    assert_eq!(t.next_due(Tick(0)), Some(at(100)));
    assert_eq!(t.step(at(100)), 0, "INTE is clear");
    assert_eq!([INTR, INTS, ARMED].map(|r| t.read(at(100), r)), [1, 0, 0]);
    t.write(at(100), INTE, 3);
    t.write(at(100), INTF, 2);
    assert_eq!(t.read(at(100), INTS), 3);
    t.write(at(100), INTR, 0xe);
    assert_eq!(t.read(at(100), INTR), 1);
    // Arming clears the interrupt of the alarm.
    t.write(at(100), ALARM0, 200);
    assert_eq!(t.read(at(100), INTR), 0);
    assert!(t.has_armed_alarms() && t.has_irq_enabled());
}

#[test]
fn atomic_writes() {
    for kind in [WriteKind::Set, WriteKind::Clr, WriteKind::Xor] {
        let mut t = Rp2350::new();
        for alarm in 0..3 {
            t.write(Tick(0), ALARM0 + 4 * alarm, 1);
        }
        t.write_kind(Tick(0), ARMED, 4, kind);
        assert_eq!(t.read(Tick(0), ARMED), 3);
        t.step(at(1));
        t.write_kind(at(1), INTR, 1, kind);
        assert_eq!(t.read(at(1), INTR), 2);
    }
    let mut t = Rp2350::new();
    t.write_kind(Tick(0), INTE, 5, WriteKind::Set);
    t.write_kind(Tick(0), INTE, 4, WriteKind::Clr);
    assert_eq!(t.read(Tick(0), INTE), 1);
}

#[test]
fn rp2040_has_no_locked_and_source_registers() {
    let mut t = Rp2040::new();
    t.write(Tick(0), ALARM0, 1);
    t.write(Tick(0), 0x38, 3);
    t.write(Tick(0), 0x3c, 2);
    assert_eq!(t.step(Tick(125)), 1);
    assert_eq!(
        [0x34, 0x38, 0x3c, 0x40].map(|r| t.read(Tick(125), r)),
        [1, 3, 2, 3]
    );
    t.write(Tick(125), 0x34, 1);
    assert_eq!(t.read(Tick(125), 0x40), 2);
    assert_eq!(t.read(Tick(250), TIMERAWL), 2);
}

#[test]
fn pause_drops_whole_counts_of_the_running_tick_generator() {
    let mut t = Rp2350::new();
    t.write(Tick(0), ALARM0, 20);
    t.write(Tick(10 * US + 100), PAUSE, 1);
    assert_eq!(t.read(at(15), PAUSE), 1);
    assert_eq!(time(&t, at(15)), 10);
    assert_eq!(t.next_due(at(15)), None);
    assert_eq!(t.span(at(15)).until(), u64::MAX);
    t.write(Tick(30 * US + 50), PAUSE, 0);
    assert_eq!(time(&t, Tick(31 * US - 1)), 10);
    assert_eq!(time(&t, at(31)), 11);
    assert_eq!(t.next_due(at(31)), Some(at(40)));
}

#[test]
fn dbgpause_selects_the_cores_that_stop_the_timer() {
    let mut t = Rp2350::new();
    assert_eq!(t.read(Tick(0), DBGPAUSE), 6);
    t.set_debug_halted(1, at(5));
    assert_eq!(time(&t, at(8)), 5);
    t.write(at(8), DBGPAUSE, 4);
    assert_eq!(time(&t, at(9)), 6);
    t.set_debug_halted(3, at(9));
    assert_eq!(time(&t, at(12)), 6);
    t.write(at(12), PAUSE, 1);
    t.set_debug_halted(0, at(13));
    assert_eq!(time(&t, at(14)), 6);
}

// "Set locked bit to disable write access to timer. Once set, cannot be cleared."
#[test]
fn locked_blocks_every_write_until_reset() {
    let mut t = Rp2350::new();
    t.write(Tick(0), ALARM0, 1);
    t.write(Tick(0), LOCKED, 1);
    for register in (0..=INTF).step_by(4) {
        t.write(Tick(0), register, 0xff);
    }
    t.write(Tick(0), LOCKED, 0);
    assert_eq!(t.read(Tick(0), LOCKED), 1);
    assert_eq!([PAUSE, INTE, ARMED].map(|r| t.read(Tick(0), r)), [0, 0, 1]);
    assert_eq!(time(&t, at(3)), 3);
    t.reset_at(at(4));
    assert_eq!(t.read(at(4), LOCKED), 0);
}

#[test]
fn source_counts_system_clock_cycles() {
    let mut t = Rp2350::new();
    t.write(at(2), SOURCE, 1);
    assert_eq!(time(&t, Tick(2 * US + 7)), 9);
    t.write(at(2), ALARM0, 500);
    assert_eq!(t.next_due(Tick(2 * US + 7)), Some(Tick(2 * US + 498)));
    // The tick generator kept its phase.
    t.write(Tick(4 * US + 60), SOURCE, 0);
    assert_eq!(time(&t, Tick(5 * US - 1)), 2 + 2 * US + 60);
    assert_eq!(time(&t, at(5)), 2 + 2 * US + 61);
}

#[test]
fn reset_and_a_stopped_clock() {
    let mut t = Rp2350::new();
    t.reset_at(Tick(5 * US + 100));
    assert_eq!(time(&t, Tick(6 * US - 1)), 0);
    assert_eq!(time(&t, at(6)), 1);
    t.defer(6 * US + 10, 70, true, true);
    assert_eq!(time(&t, Tick(7 * US + 69)), 1);
    assert_eq!(time(&t, Tick(7 * US + 70)), 2);
    // Without its own clock the timer misses counts, but the tick generator goes on.
    t.defer(7 * US + 70, 2 * US, true, false);
    assert_eq!(time(&t, Tick(10 * US + 69)), 2);
    assert_eq!(time(&t, Tick(10 * US + 70)), 3);
    t.write(Tick(10 * US + 70), SOURCE, 1);
    t.defer(10 * US + 70, 100, false, true);
    assert_eq!(time(&t, Tick(10 * US + 170)), 103);
}

proptest::proptest! {
    /// The predicted ticks agree with a timer that is looked at in every tick.
    #[test]
    fn deadlines_are_the_first_tick(
        ops in proptest::collection::vec((0u64..400, 0u32..9, 0u32..12), 1..24),
    ) {
        let mut t = Rp2350::new();
        let mut now = 0;
        for (wait, op, value) in ops {
            let (due, change) = (t.next_due(Tick(now)), t.span(Tick(now)).until());
            let before = time(&t, Tick(now));
            for tick in now..now + wait {
                proptest::prop_assert_eq!(time(&t, Tick(tick)) != before, tick >= change);
                let mut copy = t.clone();
                copy.step(Tick(tick));
                let fired = copy.read(Tick(tick), INTR) != t.read(Tick(tick), INTR);
                proptest::prop_assert_eq!(fired, due.is_some_and(|d| d.0 <= tick));
            }
            now += wait;
            let tick = Tick(now);
            t.step(tick);
            let low = t.debug_read(tick, TIMERAWL);
            match op {
                0 | 1 => t.write(tick, ALARM0 + 4 * (value & 3), low.wrapping_add(value)),
                2 => t.write(tick, PAUSE, value),
                3 => t.write(tick, SOURCE, value),
                4 => t.set_debug_halted(value as u8 & 3, tick),
                5 => t.write(tick, INTR, value),
                6 => {
                    t.defer(now, value.into(), value & 1 != 0, value & 2 != 0);
                    now += u64::from(value);
                }
                7 => set_time(&mut t, tick, (1 << 32) - u64::from(value)),
                _ => t.reset_at(tick),
            }
        }
    }
}
