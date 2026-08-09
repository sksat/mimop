//! Shared RP-family UART host-injection glue.
//!
//! RP2040 and RP2350 both instantiate the same PL011 IP, so the mapping
//! from the peripheral's paced-RX enqueue result to the board-level
//! [`UartRxAccept`] status lives here rather than being duplicated (and
//! drifting) in each SoC crate.

use essiun_core::board::UartRxAccept;
use essiun_peripheral_ip::pl011::RxEnqueue;

/// Translate a PL011 paced-RX enqueue outcome into the board-level status
/// reported to hosts (web worker, CLI).
pub fn rx_enqueue_to_accept(result: RxEnqueue) -> UartRxAccept {
    match result {
        RxEnqueue::Accepted { due } => UartRxAccept::Accepted {
            due_tick: Some(due),
        },
        RxEnqueue::ReceiverDisabled => UartRxAccept::ReceiverDisabled,
        RxEnqueue::BaudUnconfigured => UartRxAccept::BaudUnconfigured,
        RxEnqueue::QueueFull { retry_tick } => UartRxAccept::QueueFull { retry_tick },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_every_enqueue_outcome() {
        assert_eq!(
            rx_enqueue_to_accept(RxEnqueue::Accepted { due: 42 }),
            UartRxAccept::Accepted { due_tick: Some(42) }
        );
        assert_eq!(
            rx_enqueue_to_accept(RxEnqueue::ReceiverDisabled),
            UartRxAccept::ReceiverDisabled
        );
        assert_eq!(
            rx_enqueue_to_accept(RxEnqueue::BaudUnconfigured),
            UartRxAccept::BaudUnconfigured
        );
        assert_eq!(
            rx_enqueue_to_accept(RxEnqueue::QueueFull { retry_tick: 7 }),
            UartRxAccept::QueueFull { retry_tick: 7 }
        );
    }
}
