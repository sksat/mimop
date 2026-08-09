//! WF-E: property-based tests for the baud-rate paced UART RX wire.
//!
//! The paced path promises that a host-injected byte becomes visible to
//! firmware exactly one frame time (at the programmed baud) after the byte
//! ahead of it, entirely in virtual time. These tests pin the promises that
//! make that safe to replay:
//!
//! - a byte commits at exactly the tick `enqueue_rx_paced` reported;
//! - commit order equals push order;
//! - reprogramming the baud divisors never retimes bytes already on the wire;
//! - disabling the receiver takes the wire idle (queued bytes never surface);
//! - the same action sequence yields a byte-identical commit trace, however
//!   the host slices virtual time.

use std::collections::VecDeque;

use proptest::prelude::*;

use essiun_peripheral_ip::pl011::RxEnqueue;
use essiun_rp2040::uart::Uart;

/// One step of a randomised host/firmware interleaving.
#[derive(Debug, Clone)]
enum RxAction {
    /// Host injects a byte on the RX wire.
    Push(u8),
    /// Virtual time advances (firmware busy elsewhere).
    Wait(u64),
    /// Firmware reprograms the baud generator (UARTIBRD / UARTFBRD).
    SetBaud(u16, u8),
    /// Firmware reprograms the frame format (UARTLCR_H).
    SetLineControl(u8),
    /// Firmware clears CR.RXE — the wire goes idle.
    DisableRx,
    /// Firmware sets CR.UARTEN | CR.RXE again.
    EnableRx,
}

fn arb_rx_action() -> impl Strategy<Value = RxAction> {
    prop_oneof![
        6 => any::<u8>().prop_map(RxAction::Push),
        6 => (0u64..40_000).prop_map(RxAction::Wait),
        2 => (1u16..=300, 0u8..64).prop_map(|(i, f)| RxAction::SetBaud(i, f)),
        1 => any::<u8>().prop_map(RxAction::SetLineControl),
        1 => Just(RxAction::DisableRx),
        1 => Just(RxAction::EnableRx),
    ]
}

/// Commit trace entry: the virtual tick at which a byte became readable, and
/// the byte itself.
type Commit = (u64, u8);

/// Drives a `Uart` the way `Rp2040System::step_one` does — commit whatever is
/// due, let the firmware drain the FIFO — while recording the trace.
struct Wire {
    uart: Uart,
    tick: u64,
    /// Bytes accepted onto the wire, with the commit tick the peripheral
    /// promised, in enqueue order. Entries leave the front as they commit.
    promised: VecDeque<Commit>,
    /// Bytes actually observed at UARTDR, with their commit tick.
    observed: Vec<Commit>,
    /// (promised, observed) pairs that disagreed — must stay empty.
    mismatches: Vec<(Commit, Commit)>,
}

impl Wire {
    fn new() -> Self {
        let mut uart = Uart::new();
        // 8N1 @ ~115200 baud on a 48 MHz clk_peri.
        uart.write(0x024, 26); // IBRD
        uart.write(0x028, 3); // FBRD
        uart.write(0x02C, 0b11 << 5); // LCR_H: 8 data bits, 1 stop, no parity
        uart.write(0x030, 1 | (1 << 9)); // UARTEN | RXE
        Self {
            uart,
            tick: 0,
            promised: VecDeque::new(),
            observed: Vec::new(),
            mismatches: Vec::new(),
        }
    }

    /// Commit anything due at the current tick and drain the FIFO, so the
    /// 32-entry RX FIFO never overruns and every commit stays observable.
    fn settle(&mut self) {
        self.uart.commit_due_rx(self.tick);
        while self.uart.rx_available() {
            let byte = (self.uart.read_dr() & 0xFF) as u8;
            let commit = (self.tick, byte);
            self.observed.push(commit);
            if let Some(promise) = self.promised.pop_front()
                && promise != commit
            {
                self.mismatches.push((promise, commit));
            }
        }
    }

    /// Advance virtual time by `delta`, stopping at every commit tick on the
    /// way. Equivalent to stepping one tick at a time (the SoC calls
    /// `commit_due_rx(now)` every tick, and it fires for every `due <= now`),
    /// but skips the millions of idle ticks between frames.
    fn advance(&mut self, delta: u64) {
        let target = self.tick.saturating_add(delta);
        while let Some(due) = self.uart.next_rx_due(self.tick) {
            if due > target {
                break;
            }
            self.tick = due;
            self.settle();
        }
        self.tick = target;
        self.settle();
    }

    fn apply(&mut self, action: &RxAction) {
        match action {
            RxAction::Push(byte) => {
                if let RxEnqueue::Accepted { due } = self.uart.enqueue_rx_paced(*byte, self.tick) {
                    self.promised.push_back((due, *byte));
                }
            }
            RxAction::Wait(n) => self.advance(*n),
            RxAction::SetBaud(ibrd, fbrd) => {
                self.uart.write(0x024, u32::from(*ibrd));
                self.uart.write(0x028, u32::from(*fbrd));
            }
            RxAction::SetLineControl(lcr_h) => {
                self.uart.write(0x02C, u32::from(*lcr_h));
            }
            RxAction::DisableRx => {
                self.uart.write(0x030, 1); // UARTEN set, RXE cleared
                // The wire went idle: bytes still in flight never arrive.
                self.promised.clear();
            }
            RxAction::EnableRx => {
                self.uart.write(0x030, 1 | (1 << 9));
            }
        }
    }
}

/// Apply an action sequence, then let virtual time run far enough for
/// everything still in flight to land.
fn run(actions: &[RxAction]) -> Wire {
    let mut wire = Wire::new();
    for action in actions {
        wire.apply(action);
    }
    wire.advance(1 << 40);
    wire
}

proptest! {
    /// Every accepted byte commits at exactly the tick `enqueue_rx_paced`
    /// promised. This subsumes several guarantees at once: a mid-flight baud
    /// or line-control change never retimes a byte already on the wire, and
    /// `DisableRx` really does take the wire idle (a byte whose promise was
    /// dropped must never show up).
    #[test]
    fn commits_land_on_their_promised_tick(
        actions in prop::collection::vec(arb_rx_action(), 0..60)
    ) {
        let wire = run(&actions);
        prop_assert!(
            wire.mismatches.is_empty(),
            "commit did not match the promised (tick, byte): {:?}",
            wire.mismatches
        );
        prop_assert!(
            wire.promised.is_empty(),
            "every promised byte must have committed, {} left",
            wire.promised.len()
        );
    }

    /// Commit ticks never go backwards and every observed byte comes from the
    /// push sequence, in order (no reordering, duplication, or invention).
    #[test]
    fn commit_order_matches_push_order(
        actions in prop::collection::vec(arb_rx_action(), 0..60)
    ) {
        let wire = run(&actions);
        for pair in wire.observed.windows(2) {
            prop_assert!(pair[0].0 <= pair[1].0, "commit ticks must not go backwards");
        }
        // The observed byte sequence must be a subsequence of the pushed one
        // (bytes may be dropped by an RX disable or a full wire, never
        // reordered).
        let pushed: Vec<u8> = actions
            .iter()
            .filter_map(|a| match a {
                RxAction::Push(b) => Some(*b),
                _ => None,
            })
            .collect();
        let mut remaining = pushed.iter();
        for (_, byte) in &wire.observed {
            prop_assert!(
                remaining.any(|p| p == byte),
                "observed byte {byte:#04x} breaks push order"
            );
        }
    }

    /// Determinism: the same action sequence produces a byte-identical
    /// (tick, byte) commit trace. No wall clock is involved anywhere.
    #[test]
    fn identical_action_sequences_replay_identically(
        actions in prop::collection::vec(arb_rx_action(), 0..60)
    ) {
        prop_assert_eq!(run(&actions).observed, run(&actions).observed);
    }

    /// How the host slices virtual time must not change the trace: one big
    /// jump and many small jumps produce the same commits. This is what makes
    /// the emulator-side pacing immune to the worker's `batchSize` (the
    /// wall-clock leak UI-7's one-byte-per-iteration drain had).
    #[test]
    fn tick_slicing_does_not_change_the_trace(
        bytes in prop::collection::vec(any::<u8>(), 1..12),
        slice in 1u64..5_000,
    ) {
        let mut coarse = Wire::new();
        let mut fine = Wire::new();
        for b in &bytes {
            coarse.uart.enqueue_rx_paced(*b, coarse.tick);
            fine.uart.enqueue_rx_paced(*b, fine.tick);
        }
        // 12 frames' worth of ticks — comfortably past the last arrival.
        let total = 12 * 11_000u64;
        coarse.advance(total);
        let mut done = 0;
        while done < total {
            let step = slice.min(total - done);
            fine.advance(step);
            done += step;
        }
        prop_assert_eq!(coarse.observed, fine.observed);
    }

    /// A bulk push at a single tick is spread over the wire: N bytes take
    /// N frame times to all become visible, never arriving together.
    #[test]
    fn bulk_push_never_lands_on_one_tick(bytes in prop::collection::vec(any::<u8>(), 2..40)) {
        let mut wire = Wire::new();
        for b in &bytes {
            wire.uart.enqueue_rx_paced(*b, 0);
        }
        wire.advance(1 << 40);
        prop_assert_eq!(wire.observed.len(), bytes.len());
        let ticks: Vec<u64> = wire.observed.iter().map(|(t, _)| *t).collect();
        for pair in ticks.windows(2) {
            prop_assert!(
                pair[1] > pair[0],
                "two bytes committed on the same tick ({}), pacing collapsed",
                pair[0]
            );
        }
    }
}
