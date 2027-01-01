//! RM0433 Rev 9 §2.6 Table 9 p.138. BOOT pin low.
use crate::Package;

// RM0433 Rev 9 §12.3.1. PXnSO resets to 0 only when PXn_C is bonded without PXn.
// Otherwise it resets to 1 (open), including all four pairs on TFBGA240.
pub(crate) fn pmcr_reset(package: Package) -> u32 {
    match package {
        Package::Lqfp144 => 0x0300_0000,
        Package::Tfbga240 => 0x0f00_0000,
    }
}
pub(crate) const PMCR_MASK: u32 = 0x0fe0_03ff;
pub fn implemented(offset: u32) -> bool {
    matches!(
        offset,
        4 | 8 | 12 | 16 | 20 | 0x18 | 0x20 | 0x2c | 0x124 | 0x308
    )
}

pub fn read(
    offset: u32,
    exticr: &[u32; 4],
    pwr: &crate::pwr::Pwr,
    cccsr: u32,
    pmcr: u32,
    csi: bool,
    package: Package,
) -> Option<u32> {
    Some(match offset {
        4 => pmcr,
        8 | 12 | 16 | 20 => exticr[(offset as usize - 8) / 4],
        0x20 => cccsr | (u32::from(csi && cccsr & 1 != 0) << 8),
        0x2c => pwr.oden.into(),
        // RM0433 Rev 9 §12.3.11 calls LQFP144 TQFP144.
        0x124 => match package {
            Package::Lqfp144 => 2,
            Package::Tfbga240 => 8,
        },
        0x308 => 0x0800_0000,
        _ => return None,
    })
}
pub(crate) fn write(
    pwr: &mut crate::pwr::Pwr,
    cccsr: &mut u32,
    pmcr: &mut u32,
    exticr: &mut [u32; 4],
    offset: u32,
    value: u32,
    lanes: u32,
) -> Result<(), &'static str> {
    if offset == 4 {
        *pmcr = mimop_stm32_common::ip::merge(*pmcr, value, lanes, PMCR_MASK);
    }
    if matches!(offset, 8 | 12 | 16 | 20) {
        let slot = &mut exticr[(offset as usize - 8) / 4];
        *slot = mimop_stm32_common::ip::merge(*slot, value, lanes, 0xffff);
    }
    if offset == 0x20 {
        *cccsr = mimop_stm32_common::ip::merge(*cccsr, value, lanes, 0x10003);
    }
    if offset == 0x2c && lanes & 1 != 0 {
        if value & 1 != 0 && pwr.vos() > 1 {
            return Err("SYSCFG_PWRCR.ODEN requires PWR_D3CR.VOS1");
        }
        pwr.oden = value & 1 != 0;
    }
    Ok(())
}
