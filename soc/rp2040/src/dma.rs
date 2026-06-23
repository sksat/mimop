//! RP2040 DMA controller (12 channels).
//!
//! Phase R-4 PoC step 2: the implementation has been hoisted to
//! `essiun_rp_common::dma` so RP2350 (16 channels) can instantiate the
//! same generic `DmaControllerN<N>` without duplicating ~1500 lines of
//! channel-state, MMIO-decode, and IRQ logic. This file is now a thin
//! re-export so existing call sites continue to compile unchanged.
//!
//! Base address: 0x50000000, 4KB block.
//! Each channel has a 0x40 stride with 4 alias groups.
//! Reference: RP2040 Datasheet §2.5.

pub use essiun_rp_common::dma::*;
