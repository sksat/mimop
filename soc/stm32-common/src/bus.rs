//! STM32 peripheral windows.
// RM0383 §2.2.2 and RM0008 §3.3 map each peripheral bit to one word.
#[inline(always)]
pub fn peripheral_alias(address: u32) -> Option<(u32, u32)> {
    let offset = address.checked_sub(0x4200_0000)?;
    (offset < 0x0200_0000).then_some((0x4000_0000 + (offset >> 5), (offset >> 2) & 7))
}
