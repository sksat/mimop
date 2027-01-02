//! EXC_RETURN values and the vector table. Exception entry and return are in
//! [`crate::sysexc`].

use crate::scs::Scs;

pub use super::v7m::exception::{
    EXC_RETURN_HANDLER_MSP, EXC_RETURN_HANDLER_MSP_FP, EXC_RETURN_THREAD_MSP,
    EXC_RETURN_THREAD_MSP_FP, EXC_RETURN_THREAD_PSP, EXC_RETURN_THREAD_PSP_FP, is_exc_return,
};

/// Vector-table slot address of `exception_number` (VTOR + 4n).
pub fn vector_address(scs: &Scs, exception_number: u16) -> u32 {
    scs.vtor().wrapping_add((exception_number as u32) * 4)
}
