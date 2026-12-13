//! RM0433 §2.6 BOOT pin low. 要確認 PKGR code 2 for LQFP144.
pub fn implemented(offset: u32) -> bool {
    matches!(offset, 0x2c | 0x124 | 0x308)
}

pub fn read(offset: u32, pwr: &crate::pwr::Pwr) -> Option<u32> {
    Some(match offset {
        0x2c => pwr.oden.into(),
        0x124 => 2,
        0x308 => 0x0800_0000,
        _ => return None,
    })
}
pub(crate) fn write(
    pwr: &mut crate::pwr::Pwr,
    offset: u32,
    value: u32,
    lanes: u32,
) -> Result<(), &'static str> {
    if offset == 0x2c && lanes & 1 != 0 {
        if value & 1 != 0 && pwr.vos() > 1 {
            return Err("SYSCFG_PWRCR.ODEN requires PWR_D3CR.VOS1");
        }
        pwr.oden = value & 1 != 0;
    }
    Ok(())
}
