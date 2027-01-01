//! STM32 peripheral windows.
// RM0383 §2.2.2 and RM0008 §3.3 map each peripheral bit to one word.
#[inline(always)]
pub fn peripheral_alias(address: u32) -> Option<(u32, u32)> {
    let offset = address.checked_sub(0x4200_0000)?;
    (offset < 0x0200_0000).then_some((0x4000_0000 + (offset >> 5), (offset >> 2) & 7))
}

// Bus contract for 8/16-bit accesses (R = one register read, select the
// addressed little-endian lane; W = repeat the datum x4/x2 on all lanes).
//
// Family   APB read/write   AHB read/write       Bridge / GPIO sections
// F103     R/W incl. GPIO   R/selected lanes     RM0008 §§3.1, 9.2
// F411     R/W              R/selected lanes     RM0383 §§2.1.7, 8.4
// F446     R/W              R/selected lanes     RM0390 §§2.1.8, 7.4
// G071     R/W              R/selected lanes     RM0444 §§2.1, 7.5 (IOP)
// L476     R/W              R/selected lanes     RM0351 §§2.1.6, 8.5
// H743/753 R/W (*)          R/selected lanes     RM0433 §§2.1.3, 11.4
//
// (*) RM0433 §2.1.3 describes APB-to-AHB replication of narrow data.
// §16.4.6 shows the reverse for BDMA assuming a bridge ignoring HSIZE.
// Use that bridge model for ordinary APB writes from every master.
// Narrow data ports retain the transfer size for FIFO consumption/packing.
//
// A word-only APB register receives a word from the bridge. A word-only
// AHB slave has no such bridge. Report unsupported widths before touching
// the device; the manuals do not generally specify the bus error response.
// Flash array programming, USB packet memory, PPB and bit-band translation
// retain their own access rules.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Register {
    Apb,
    ApbHalf,
    Native,
    WordOnly,
    GpioLock,
}

impl Register {
    // RM0008 §4.4, RM0383/RM0390 §4.4: fixed CRC is word-only.
    // RM0351 §15.4, RM0444 §14.4, RM0433 §21.4: only DR admits
    // right-aligned narrow transfers on the programmable CRC.
    pub fn crc(address: u32) -> Self {
        if address & 0x3ff == 0 {
            Self::Native
        } else {
            Self::WordOnly
        }
    }

    // GPIOx_LCKR requires a word even on GPIO ports with byte enables.
    pub fn gpio(address: u32) -> Self {
        if address & 0x3fc == 0x1c {
            Self::GpioLock
        } else {
            Self::Native
        }
    }

    #[inline(always)]
    pub fn lanes(
        address: u32,
        mask: u32,
        attention: &mut mimop::op_limits::BusAttention,
        register: impl FnOnce() -> Self,
    ) -> Option<u32> {
        if mask == u32::MAX {
            return Some(mask);
        }
        match register() {
            kind @ (Self::WordOnly | Self::GpioLock) => {
                attention.set_unsupported_if_absent(|| {
                    format!("unsupported: word access required at {address:#010x}")
                });
                // RM0383 §8.4.8: an invalid transfer aborts a pending lock.
                (kind == Self::GpioLock).then_some(mask)
            }
            Self::Apb => Some(u32::MAX),
            Self::ApbHalf if mask.count_ones() == 8 => Some(u32::MAX),
            _ => Some(mask),
        }
    }

    // Drive write data directly. Reading to fill untouched lanes would
    // acknowledge flags and dequeue data on registers with read effects.
    #[inline(always)]
    pub fn write(
        address: u32,
        value: u32,
        mask: u32,
        attention: &mut mimop::op_limits::BusAttention,
        register: impl FnOnce() -> Self,
    ) -> Option<(u32, u32)> {
        if mask == u32::MAX {
            return Some((value, mask));
        }
        let lanes = Self::lanes(address, mask, attention, register)?;
        let data = if lanes == mask {
            value << ((address & 3) * 8)
        } else if mask.count_ones() == 8 {
            (value & 0xff) * 0x0101_0101
        } else {
            (value & 0xffff) * 0x0001_0001
        };
        Some((data, lanes))
    }
}
