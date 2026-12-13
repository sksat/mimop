//! RM0433 §2.6 BOOT pin low. 要確認 PKGR code 2 for LQFP144.
pub fn implemented(offset: u32) -> bool {
    matches!(offset, 0x2c | 0x124 | 0x308)
}

pub fn read(offset: u32) -> Option<u32> {
    Some(match offset {
        0x2c => 0,
        0x124 => 2,
        0x308 => 0x0800_0000,
        _ => return None,
    })
}
pub(crate) fn write(offset: u32, value: u32, lanes: u32) -> Result<(), &'static str> {
    if offset == 0x2c && value & lanes & 1 != 0 {
        Err("VOS0 (SYSCFG_PWRCR.ODEN) not modelled in stage 1")
    } else {
        Ok(())
    }
}
