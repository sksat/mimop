//! STM32F411 DMA request routing (RM0383 Tables 27 and 28).

/// USART DMA request routing (RM0383 Tables 27 and 28).
pub fn dma_request_usart(
    controller: usize,
    stream: usize,
    channel: u32,
    direction: u32,
) -> Option<usize> {
    match (controller, stream, channel, direction) {
        (0, 5, 4, 0) | (0, 7, 6, 0) | (0, 6, 4, 1) => Some(1),
        (1, 2, 4, 0) | (1, 5, 4, 0) | (1, 7, 4, 1) => Some(0),
        (1, 1, 5, 0) | (1, 2, 5, 0) | (1, 6, 5, 1) | (1, 7, 5, 1) => Some(2),
        _ => None,
    }
}
