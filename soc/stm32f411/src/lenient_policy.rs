//! Lenient MMIO for the STM32F411 peripheral map.
use crate::{chip::Stm32f411, silicon_map};
use essiun_stm32_mainline::lenient_policy::{PeripheralBlock, SiliconMap};

impl SiliconMap for Stm32f411 {
    fn unmodelled_block(target: u32) -> Option<PeripheralBlock> {
        silicon_map::unmodelled_block(target)
    }

    fn unmodelled_slave(target: u32) -> bool {
        silicon_map::unmodelled_slave(target)
    }
}

/// Lenient MMIO policy over the STM32F411 silicon map.
#[cfg(test)]
type Stm32Policy = essiun_stm32_mainline::lenient_policy::Stm32Policy<Stm32f411>;

#[test]
fn peripheral_alias_matches_cpu_bus() {
    let check = |address| {
        let old =
            crate::cpu_bus::CpuBus::alias(address).filter(|&(target, _)| target >= 0x4000_0000);
        assert_eq!(Stm32Policy::alias(address), old, "{address:#010x}");
    };
    const START: u32 = 0x4200_0000;
    const END: u32 = 0x4400_0000;
    for address in (START..START + 0x1000).chain(END - 0x1000..END) {
        check(address);
    }
    for boundary in (START..END).step_by(0x10_0000).skip(1) {
        for address in boundary - 64..=boundary + 64 {
            check(address);
        }
    }
    for address in (START..END).step_by(4093) {
        check(address);
    }
    for address in [
        0,
        0x2200_0000,
        0x23ff_ffff,
        0x4000_0000,
        0x41ff_ffff,
        0x4400_0000,
        0x4400_0001,
        u32::MAX,
    ] {
        check(address);
    }
}
