use super::FpExtension;
use super::profile::MainlineProfile;

/// EXC_RETURN magic values (ARMv8-M, no Security Extensions, FType=1).
///
/// FType (bit 4) == 1 means the stacked frame is the *basic* 8-word integer
/// frame (no FP context). These are the values used when CONTROL.FPCA was 0
/// at exception entry.
pub const EXC_RETURN_HANDLER_MSP: u32 = 0xFFFF_FFF1;
pub const EXC_RETURN_THREAD_MSP: u32 = 0xFFFF_FFF9;
pub const EXC_RETURN_THREAD_PSP: u32 = 0xFFFF_FFFD;

/// EXC_RETURN magic values with FType (bit 4) == 0 — the *extended* frame that
/// also carries S0-S15 + FPSCR (ARMv8-M ARM B3.3 / B3.19). Emitted when
/// CONTROL.FPCA was 1 at exception entry. These differ from the basic values
/// only in bit 4 being cleared.
pub const EXC_RETURN_HANDLER_MSP_FP: u32 = 0xFFFF_FFE1;
pub const EXC_RETURN_THREAD_MSP_FP: u32 = 0xFFFF_FFE9;
pub const EXC_RETURN_THREAD_PSP_FP: u32 = 0xFFFF_FFED;

/// EXC_RETURN bit 4: FType. 1 = basic frame, 0 = extended (FP) frame.
pub const EXC_RETURN_FTYPE_BIT: u32 = 1 << 4;

/// True if `value` is in the EXC_RETURN range (`0xFFFF_FFE0` upwards).
///
/// The prefix is `0xFFFF_FFE0` (`bits[31:5]` all ones) rather than the narrower
/// `0xFFFF_FFF0` so the FType=0 *extended-frame* EXC_RETURN values
/// (0xFFFF_FFE1 / E9 / ED) are also recognised — clearing bit 4 (FType) drops
/// the value out of the old 0xFFFF_FFF0 window. Bit 5 (DCRS) is RES1 in our
/// non-secure subset, so 0xFFFF_FFE0 is the tightest prefix covering both the
/// basic (0xF1/F9/FD) and extended (0xE1/E9/ED) values.
///
/// Firmware-emitted EXC_RETURN values typically have bit 0 set (Thumb), but a
/// POP `{..., PC}` will strip bit 0 in `execute`; the prefix
/// check still classifies the stripped value correctly so the system loop
/// performs the unstacking.
pub fn is_exc_return(value: u32) -> bool {
    value & 0xFFFF_FFE0 == 0xFFFF_FFE0
}

/// Invalid architectural EXC_RETURN value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidExcReturn;

/// Check the CPU-only Armv7-M EXC_RETURN value before any frame read or state
/// mutation (DDI 0403E B1.5.8). A system must separately check
/// CCR.NONBASETHRDENA, return to Thread with other active exceptions, and
/// IPSR consistency against its own exception controller.
///
/// Armv8-M has additional DCRS/ES/S integrity rules that this profile does
/// not yet model; its existing acceptance behavior is preserved.
pub fn exc_return_integrity<P: MainlineProfile>(value: u32) -> Result<(), InvalidExcReturn> {
    if P::FPU == FpExtension::None && value & EXC_RETURN_FTYPE_BIT == 0 {
        return Err(InvalidExcReturn);
    }
    if P::ARCH.is_v7()
        && !matches!(
            value,
            EXC_RETURN_HANDLER_MSP_FP
                | EXC_RETURN_THREAD_MSP_FP
                | EXC_RETURN_THREAD_PSP_FP
                | EXC_RETURN_HANDLER_MSP
                | EXC_RETURN_THREAD_MSP
                | EXC_RETURN_THREAD_PSP
        )
    {
        Err(InvalidExcReturn)
    } else {
        Ok(())
    }
}
