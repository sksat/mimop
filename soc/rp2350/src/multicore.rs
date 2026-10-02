//! Core 1 launch handshake of the RP2350 boot ROM.
//!
//! After reset core 1 waits in the boot ROM (`wait_for_vector` in
//! `arm8_bootrom_rt0.S` of raspberrypi/pico-bootrom-rp2350; datasheet §5.3
//! "Launching code on Processor Core 1") for core 0 to send `0, 0, 1,
//! VTOR, SP, ENTRY` over the SIO FIFO, echoing every accepted word (ENTRY
//! included) and answering 0 when the sequence restarts. The RP2040 ROM
//! runs the same loop, so the handshake state machine lives in
//! [`essiun_rp_common::multicore`] and is re-exported here; see that
//! module for the protocol.
//!
//! The RP2350 glue is in `crate::system`: while core 1 is dormant, core 0's
//! FIFO writes are fed to [`Core1BootProtocol::process`], a
//! [`BootAction::Reply`] is pushed onto core 0's RX FIFO, and
//! [`BootAction::Launch`] pushes ENTRY and wakes core 1.
//!
//! Not modelled: the ROM's own `send 0` when core 1 first enters the loop
//! after reset, and the RCP-salt wait (RP2350-specific) before it.
//! pico-sdk drains core 0's RX FIFO before every 0 it sends, so launch
//! code depends on neither.
//!
//! Doorbells, TMDS and interp0/1 are out of scope here (SIO spinlocks: see
//! `crate::sio`).

pub use essiun_rp_common::multicore::{BootAction, Core1BootProtocol};

#[cfg(test)]
mod tests {
    use super::*;

    /// The RP2350 path is the shared rp-common state machine (not a
    /// diverging copy): a full handshake through the re-export launches.
    #[test]
    fn reexported_protocol_is_the_shared_rp_common_one() {
        let mut proto: essiun_rp_common::multicore::Core1BootProtocol = Core1BootProtocol::new();
        for w in [0, 0, 1, 0x2000_2000, 0x2008_0000] {
            assert_eq!(proto.process(w), BootAction::Reply(w));
        }
        assert_eq!(
            proto.process(0x2000_3001),
            BootAction::Launch {
                entry: 0x2000_3001,
                sp: 0x2008_0000,
                vtor: 0x2000_2000,
            }
        );
    }
}
