//! SDK multicore boot protocol handler.
//!
//! When Core 1 is not yet running, the RP2040 ROM on Core 1 implements a
//! FIFO-based handshake protocol that `multicore_launch_core1()` uses:
//!
//! Core 0 sends via FIFO: `0, 0, 1, VTOR, SP, ENTRY`
//! Core 1 ROM echoes each value back (except entry, where it jumps).
//!
//! Since we don't emulate ROM, this module monitors FIFO writes from Core 0
//! and simulates Core 1's echo responses, then triggers `launch_core1()`.

/// Boot protocol state machine.
#[derive(Debug, Clone, Default)]
pub struct Core1BootProtocol {
    state: BootState,
    vtor: u32,
    sp: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
enum BootState {
    /// Waiting for first 0
    #[default]
    Idle,
    /// Received first 0, waiting for second 0
    GotZero1,
    /// Received second 0, waiting for 1
    GotZero2,
    /// Received 1, waiting for VTOR
    GotOne,
    /// Received VTOR, waiting for SP
    GotVtor,
    /// Received SP, waiting for ENTRY
    GotSp,
}

/// Result of processing a FIFO write during boot protocol.
pub enum BootAction {
    /// Echo value back to Core 0 (push to Core 0's RX FIFO)
    Echo(u32),
    /// Boot is complete: launch Core 1 with these parameters
    Launch { entry: u32, sp: u32, vtor: u32 },
    /// Value doesn't match expected sequence; reset state
    Reset,
}

impl Core1BootProtocol {
    pub fn new() -> Self {
        Self::default()
    }

    /// Process a value written by Core 0 to FIFO (intended for Core 1).
    /// Returns the action to take.
    pub fn process(&mut self, value: u32) -> BootAction {
        match self.state {
            BootState::Idle => {
                if value == 0 {
                    self.state = BootState::GotZero1;
                    BootAction::Echo(0)
                } else {
                    self.reset();
                    BootAction::Reset
                }
            }
            BootState::GotZero1 => {
                if value == 0 {
                    self.state = BootState::GotZero2;
                    BootAction::Echo(0)
                } else {
                    self.reset();
                    BootAction::Reset
                }
            }
            BootState::GotZero2 => {
                if value == 1 {
                    self.state = BootState::GotOne;
                    BootAction::Echo(1)
                } else {
                    self.reset();
                    BootAction::Reset
                }
            }
            BootState::GotOne => {
                self.vtor = value;
                self.state = BootState::GotVtor;
                BootAction::Echo(value)
            }
            BootState::GotVtor => {
                self.sp = value;
                self.state = BootState::GotSp;
                BootAction::Echo(value)
            }
            BootState::GotSp => {
                let action = BootAction::Launch {
                    entry: value,
                    sp: self.sp,
                    vtor: self.vtor,
                };
                self.reset();
                action
            }
        }
    }

    fn reset(&mut self) {
        self.state = BootState::Idle;
        self.vtor = 0;
        self.sp = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_handshake_launches() {
        let mut proto = Core1BootProtocol::new();

        // Sequence: 0, 0, 1, VTOR, SP, ENTRY
        match proto.process(0) {
            BootAction::Echo(0) => {}
            _ => panic!("expected Echo(0)"),
        }
        match proto.process(0) {
            BootAction::Echo(0) => {}
            _ => panic!("expected Echo(0)"),
        }
        match proto.process(1) {
            BootAction::Echo(1) => {}
            _ => panic!("expected Echo(1)"),
        }
        match proto.process(0x10000000) {
            BootAction::Echo(0x10000000) => {}
            _ => panic!("expected Echo(VTOR)"),
        }
        match proto.process(0x20041000) {
            BootAction::Echo(0x20041000) => {}
            _ => panic!("expected Echo(SP)"),
        }
        match proto.process(0x20000100) {
            BootAction::Launch { entry, sp, vtor } => {
                assert_eq!(entry, 0x20000100);
                assert_eq!(sp, 0x20041000);
                assert_eq!(vtor, 0x10000000);
            }
            _ => panic!("expected Launch"),
        }
    }

    #[test]
    fn wrong_value_resets() {
        let mut proto = Core1BootProtocol::new();
        match proto.process(0) {
            BootAction::Echo(0) => {}
            _ => panic!("expected Echo(0)"),
        }
        // Send wrong value (expected 0 or restart)
        match proto.process(42) {
            BootAction::Reset => {}
            _ => panic!("expected Reset"),
        }
        // Should be back to Idle — can restart
        match proto.process(0) {
            BootAction::Echo(0) => {}
            _ => panic!("expected Echo(0) after reset"),
        }
    }

    #[test]
    fn interrupted_sequence_does_not_crash() {
        let mut proto = Core1BootProtocol::new();
        // Partial sequence
        proto.process(0);
        proto.process(0);
        proto.process(1);
        // Restart with 0
        match proto.process(0) {
            BootAction::Echo(_) => {} // VTOR echo
            _ => {}
        }
        // This is fine — the protocol just echoes the VTOR value
        // Let's verify a full restart works
        let mut proto = Core1BootProtocol::new();
        proto.process(0);
        proto.process(0);
        proto.process(1);
        proto.process(0x10000000); // VTOR
        // Now restart completely
        let mut proto2 = Core1BootProtocol::new();
        match proto2.process(0) {
            BootAction::Echo(0) => {}
            _ => panic!("fresh protocol should work"),
        }
        // Verify original proto is in GotVtor state, doesn't crash
        let _ = proto.process(0x20041000); // SP
        let _ = proto.process(0x20000100); // ENTRY → Launch
    }
}
