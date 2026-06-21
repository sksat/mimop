//! Multicore launch boot protocol for RP2350.
//!
//! Direct port of the RP2040 sibling — the pico-sdk's
//! `multicore_launch_core1()` performs the same FIFO handshake on both
//! parts, so we re-use the state machine verbatim. The protocol is:
//!
//! Core 0 sends via FIFO: `0, 0, 1, VTOR, SP, ENTRY`
//! The ROM on Core 1 echoes each value back to Core 0 (so the SDK can
//! verify sync), except for `ENTRY`, which makes Core 1 jump.
//!
//! We don't emulate the Core 1 ROM. Instead, while Core 1 is still
//! dormant the system layer intercepts core0 FIFO writes, feeds them
//! into [`Core1BootProtocol::process`], and injects the echo back
//! into core0's RX FIFO. The final `ENTRY` value produces a
//! [`BootAction::Launch`] that wakes core1 with the captured
//! VTOR/SP/ENTRY.
//!
//! Spinlocks, doorbells, TMDS, integer divider and interp0/1 are out of
//! scope for this MVP. See knownLimitations in the task description.

/// FIFO handshake state machine driving Core 1 launch.
#[derive(Debug, Clone, Default)]
pub struct Core1BootProtocol {
    state: BootState,
    vtor: u32,
    sp: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
enum BootState {
    #[default]
    Idle,
    GotZero1,
    GotZero2,
    GotOne,
    GotVtor,
    GotSp,
}

/// Action the system layer must take in response to one FIFO write
/// during the handshake.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BootAction {
    /// Push `value` back onto core 0's RX FIFO (ROM echo).
    Echo(u32),
    /// Handshake complete — wake core 1 with the captured launch params.
    Launch { entry: u32, sp: u32, vtor: u32 },
    /// Value did not match the expected sequence; protocol restarted.
    Reset,
}

impl Core1BootProtocol {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed one value written by core 0 into the protocol. Pure state
    /// transition + a returned [`BootAction`] — does not touch the FIFO.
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
        assert_eq!(proto.process(0), BootAction::Echo(0));
        assert_eq!(proto.process(0), BootAction::Echo(0));
        assert_eq!(proto.process(1), BootAction::Echo(1));
        assert_eq!(proto.process(0x2000_2000), BootAction::Echo(0x2000_2000));
        assert_eq!(proto.process(0x2008_0000), BootAction::Echo(0x2008_0000));
        assert_eq!(
            proto.process(0x2000_3001),
            BootAction::Launch {
                entry: 0x2000_3001,
                sp: 0x2008_0000,
                vtor: 0x2000_2000,
            }
        );
    }

    #[test]
    fn wrong_value_resets() {
        let mut proto = Core1BootProtocol::new();
        assert_eq!(proto.process(0), BootAction::Echo(0));
        assert_eq!(proto.process(42), BootAction::Reset);
        // After reset, can restart cleanly.
        assert_eq!(proto.process(0), BootAction::Echo(0));
    }

    #[test]
    fn captures_vtor_and_sp_across_calls() {
        // VTOR / SP are stored across the multiple process() calls, then
        // passed into BootAction::Launch with the final ENTRY value. The
        // captured values must match what was sent earlier in the sequence.
        let mut proto = Core1BootProtocol::new();
        proto.process(0);
        proto.process(0);
        proto.process(1);
        proto.process(0xAAAA_AAAA); // VTOR
        proto.process(0xBBBB_BBBB); // SP
        match proto.process(0xCCCC_CCCC) {
            BootAction::Launch { entry, sp, vtor } => {
                assert_eq!(entry, 0xCCCC_CCCC);
                assert_eq!(sp, 0xBBBB_BBBB);
                assert_eq!(vtor, 0xAAAA_AAAA);
            }
            other => panic!("expected Launch, got {other:?}"),
        }
    }
}
