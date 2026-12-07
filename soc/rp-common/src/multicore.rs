//! Core 1 launch handshake of the RP-family boot ROMs (RP2040, RP2350).
//!
//! After reset core 1 waits in the boot ROM for core 0 to send
//! `0, 0, 1, VTOR, SP, ENTRY` over the SIO inter-core FIFO (RP2040:
//! `bootrom/bootrom_rt0.S` of raspberrypi/pico-bootrom-rp2040, datasheet
//! bootrom chapter "Launching Code On Processor Core 1"; RP2350:
//! `wait_for_vector` in `arm8_bootrom_rt0.S` of
//! raspberrypi/pico-bootrom-rp2350, datasheet §5.3 "Launching code on
//! Processor Core 1"). pico-sdk's `multicore_launch_core1_raw` pushes each
//! word and pops the reply, advancing only when `reply == word` — for
//! ENTRY too — and restarting from the first 0 on a mismatch. Both ROMs
//! run the same loop:
//!
//! ```text
//! core_0_handshake_loop:
//!     drain own RX FIFO; send 0; receive x    // any received 0 -> loop
//!     if x != 1 -> core_0_handshake_loop      //   (i.e. reply 0 again)
//!     echo 1;    receive VTOR                 // 0 -> loop
//!     echo VTOR; receive SP                   // 0 -> loop
//!     echo SP;   receive ENTRY                // 0 -> loop
//!     echo ENTRY; launch (VTOR, SP, ENTRY)
//! ```
//!
//! So every word core 0 sends gets exactly one reply: the echo when it is
//! the expected word, and 0 when the sequence restarts (a 0, or a non-1
//! word where the ROM waits for the 1). The FIFO-visible protocol is
//! identical on both SoCs, so this state machine has no per-SoC
//! parameters; the SoC crates re-export it as `essiun_rp2040::multicore`
//! / `essiun_rp2350::multicore`.
//!
//! We don't emulate the ROM code. While core 1 is dormant the SoC system
//! layer intercepts core 0's FIFO writes, feeds them into
//! [`Core1BootProtocol::process`] and pushes the reply onto core 0's RX
//! FIFO; the ENTRY word produces [`BootAction::Launch`] (reply = ENTRY,
//! then wake core 1).
//!
//! Not modelled: the ROM's own `send 0` when core 1 first enters the loop
//! after reset (pico-sdk drains core 0's RX FIFO before every 0 it sends,
//! so launch code does not depend on it), and — on RP2350 only — the
//! RCP-salt wait the ROM performs before that first 0.

/// FIFO handshake state machine driving Core 1 launch.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Core1BootProtocol {
    state: BootState,
    vtor: u32,
    sp: u32,
}

/// The word the ROM waits for next.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum BootState {
    /// It has (re)sent 0 and waits for the 1 (a 0 restarts).
    #[default]
    One,
    Vtor,
    Sp,
    Entry,
}

/// Action the system layer must take in response to one FIFO write
/// during the handshake.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum BootAction {
    /// Push `value` onto core 0's RX FIFO: the ROM's echo of an accepted
    /// word, or 0 when the ROM restarts the handshake.
    Reply(u32),
    /// Handshake complete: push `entry` onto core 0's RX FIFO (the ROM
    /// echoes ENTRY too) and wake core 1 with the captured launch params.
    Launch { entry: u32, sp: u32, vtor: u32 },
}

impl Core1BootProtocol {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed one value written by core 0 into the protocol. Pure state
    /// transition + a returned [`BootAction`] — does not touch the FIFO.
    pub fn process(&mut self, value: u32) -> BootAction {
        // A 0 at any point sends the ROM back to the top of its loop,
        // which answers with 0.
        if value == 0 {
            self.reset();
            return BootAction::Reply(0);
        }
        match self.state {
            BootState::One => {
                if value == 1 {
                    self.state = BootState::Vtor;
                    BootAction::Reply(1)
                } else {
                    // `cmp r6, #1 ; bne core_0_handshake_loop`: drain,
                    // send 0, keep waiting for the 1.
                    self.reset();
                    BootAction::Reply(0)
                }
            }
            BootState::Vtor => {
                self.vtor = value;
                self.state = BootState::Sp;
                BootAction::Reply(value)
            }
            BootState::Sp => {
                self.sp = value;
                self.state = BootState::Entry;
                BootAction::Reply(value)
            }
            BootState::Entry => {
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
        self.state = BootState::One;
        self.vtor = 0;
        self.sp = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VTOR: u32 = 0x2000_2000;
    const SP: u32 = 0x2008_0000;
    const ENTRY: u32 = 0x2000_3001;

    /// pico-sdk `multicore_launch_core1_raw` against the model: push each
    /// word, advance only when the reply equals it, restart on mismatch.
    /// Returns the launch parameters and the number of words pushed.
    fn sdk_launch(proto: &mut Core1BootProtocol) -> (BootAction, usize) {
        let seq = [0, 0, 1, VTOR, SP, ENTRY];
        let (mut i, mut pushes) = (0, 0);
        loop {
            pushes += 1;
            assert!(pushes < 100, "handshake does not converge");
            let action = proto.process(seq[i]);
            let reply = match action {
                BootAction::Reply(v) => v,
                BootAction::Launch { entry, .. } => entry,
            };
            i = if reply == seq[i] { i + 1 } else { 0 };
            if i == seq.len() {
                return (action, pushes);
            }
        }
    }

    #[test]
    fn full_handshake_echoes_every_word_and_launches() {
        let mut proto = Core1BootProtocol::new();
        assert_eq!(proto.process(0), BootAction::Reply(0));
        assert_eq!(proto.process(0), BootAction::Reply(0));
        assert_eq!(proto.process(1), BootAction::Reply(1));
        assert_eq!(proto.process(VTOR), BootAction::Reply(VTOR));
        assert_eq!(proto.process(SP), BootAction::Reply(SP));
        assert_eq!(
            proto.process(ENTRY),
            BootAction::Launch {
                entry: ENTRY,
                sp: SP,
                vtor: VTOR,
            }
        );
    }

    #[test]
    fn sdk_launch_loop_completes_in_six_pushes() {
        let mut proto = Core1BootProtocol::new();
        let (action, pushes) = sdk_launch(&mut proto);
        assert_eq!(
            action,
            BootAction::Launch {
                entry: ENTRY,
                sp: SP,
                vtor: VTOR,
            }
        );
        assert_eq!(pushes, 6);
    }

    #[test]
    fn wrong_word_instead_of_one_replies_zero_and_keeps_waiting() {
        let mut proto = Core1BootProtocol::new();
        assert_eq!(proto.process(0), BootAction::Reply(0));
        // Not the 1: the ROM loops (drain, send 0).
        assert_eq!(proto.process(42), BootAction::Reply(0));
        assert_eq!(proto.process(42), BootAction::Reply(0));
        // The 1 is still accepted afterwards.
        assert_eq!(proto.process(1), BootAction::Reply(1));
    }

    #[test]
    fn zero_mid_sequence_restarts_with_a_zero_reply() {
        for stop in 1..=3 {
            let mut proto = Core1BootProtocol::new();
            proto.process(0);
            proto.process(0);
            let words = [1, VTOR, SP];
            for &w in &words[..stop] {
                assert_eq!(proto.process(w), BootAction::Reply(w));
            }
            // A 0 where VTOR / SP / ENTRY is expected restarts the loop.
            assert_eq!(proto.process(0), BootAction::Reply(0));
            // ... so the old VTOR/SP are forgotten and a full sequence works.
            assert_eq!(proto.process(1), BootAction::Reply(1));
            assert_eq!(proto.process(0xAAAA_AAAA), BootAction::Reply(0xAAAA_AAAA));
            assert_eq!(proto.process(0xBBBB_BBBB), BootAction::Reply(0xBBBB_BBBB));
            assert_eq!(
                proto.process(0xCCCC_CCCC),
                BootAction::Launch {
                    entry: 0xCCCC_CCCC,
                    sp: 0xBBBB_BBBB,
                    vtor: 0xAAAA_AAAA,
                }
            );
        }
    }

    #[test]
    fn sdk_loop_recovers_from_a_partial_earlier_sequence() {
        // A previous, abandoned attempt left the ROM waiting for SP.
        let mut proto = Core1BootProtocol::new();
        for w in [0, 0, 1, 0x1111_1111] {
            proto.process(w);
        }
        let (action, _) = sdk_launch(&mut proto);
        assert_eq!(
            action,
            BootAction::Launch {
                entry: ENTRY,
                sp: SP,
                vtor: VTOR,
            }
        );
    }
}
