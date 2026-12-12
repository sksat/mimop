//! G0 DMAMUX IDs (RM0444, DMAMUX assignment of multiplexer inputs to resources).
pub const USART1_RX: u8 = 50;
pub const USART1_TX: u8 = 51;
pub const USART2_RX: u8 = 52;
pub const USART2_TX: u8 = 53;
pub const LPUART1_RX: u8 = 14;
pub const LPUART1_TX: u8 = 15;
pub fn usart_request(id: u8) -> Option<(usize, bool)> {
    match id {
        USART1_RX => Some((0, false)),
        USART1_TX => Some((0, true)),
        USART2_RX => Some((1, false)),
        USART2_TX => Some((1, true)),
        LPUART1_RX => Some((2, false)),
        LPUART1_TX => Some((2, true)),
        _ => None,
    }
}
