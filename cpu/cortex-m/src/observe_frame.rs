//! Architectural frame locations for observed Cortex-M steps.

/// Byte offset of the stacked return address. The FP extension appends
/// S0-S15/FPSCR after xPSR, so the offset is the same for both frame kinds
/// (ARMv7-M ARM B1.5.7, ARMv8-M ARM B3.19).
pub const STACKED_PC_OFFSET: u32 = 0x18;

/// Return the frame base and stacked PC offset selected by EXC_RETURN.
/// `pre_msp` is sampled before the step; `post_psp` is sampled after it.
/// An MSP handler may already have pushed registers when this is called,
/// so an MSP frame is recomputed from the pre-entry SP (PushStack alignment).
pub fn locate(pre_msp: u32, post_psp: u32, exc_return: u32, stkalign: bool) -> (u32, u32) {
    let extended = exc_return & (1 << 4) == 0;
    let size = if extended { 0x68u32 } else { 0x20u32 };
    let base = if exc_return & 4 != 0 {
        post_psp
    } else {
        let base = pre_msp.wrapping_sub(size);
        if stkalign { base & !7 } else { base }
    };
    (base, STACKED_PC_OFFSET)
}

#[cfg(test)]
mod tests {
    use super::locate;
    #[test]
    fn basic_and_extended_frames_on_both_stacks() {
        assert_eq!(locate(0x1004, 0x2000, 0xffff_fff9, true), (0xfe0, 0x18));
        assert_eq!(locate(0x1004, 0x2000, 0xffff_fff9, false), (0xfe4, 0x18));
        assert_eq!(locate(0x1000, 0x1fe0, 0xffff_fffd, true), (0x1fe0, 0x18));
        assert_eq!(locate(0x1004, 0x1f98, 0xffff_ffed, true), (0x1f98, 0x18));
        assert_eq!(locate(0x1004, 0x2000, 0xffff_ffe9, true), (0xf98, 0x18));
    }
}
