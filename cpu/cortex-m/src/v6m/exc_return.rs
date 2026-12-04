//! EXC_RETURN recognition shared by the executor (BX / POP to PC leave the
//! value in PC as a sentinel) and the SoC's exception-return path.

/// EXC_RETURN magic values (Cortex-M0+).
/// Only Thread/Handler with MSP/PSP are relevant.
pub const EXC_RETURN_HANDLER_MSP: u32 = 0xFFFFFFF1;
pub const EXC_RETURN_THREAD_MSP: u32 = 0xFFFFFFF9;
pub const EXC_RETURN_THREAD_PSP: u32 = 0xFFFFFFFD;

/// Check if a value is an EXC_RETURN pattern.
pub fn is_exc_return(value: u32) -> bool {
    value & 0xFFFFFFF0 == 0xFFFFFFF0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_exc_return_detection() {
        assert!(is_exc_return(EXC_RETURN_HANDLER_MSP));
        assert!(is_exc_return(EXC_RETURN_THREAD_MSP));
        assert!(is_exc_return(EXC_RETURN_THREAD_PSP));
        assert!(!is_exc_return(0x20001000));
        assert!(!is_exc_return(0));
    }
}
