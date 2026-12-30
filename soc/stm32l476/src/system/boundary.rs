#[path = "../../../stm32-common/tests/support/boundary.rs"]
mod support;
use super::*;
use crate::{gpio::PortId, i2c::I2cId, memory_map as m, spi::SpiId, tim::TimId, usart::UsartId};
#[test]
fn boundary_caches_match_full_rebuild() {
    let mut sys = Stm32l476System::new(true);
    let mut full = Stm32l476System::new(true);
    let mut bases = vec![
        m::DMA1_BASE,
        m::DMA2_BASE,
        m::ADC1_BASE,
        m::ADC_COMMON_BASE,
        m::SYSCFG_BASE,
        m::FLASH_INTERFACE_BASE,
        0x5000_0000,
        m::EXTI_BASE,
        0x4000_2c00,
        0x4000_3000,
        m::DBGMCU_BASE,
    ];
    bases.extend(PortId::ALL.map(PortId::base));
    bases.extend(TimId::ALL.map(TimId::base));
    bases.extend(SpiId::ALL.map(SpiId::base));
    bases.extend(I2cId::ALL.map(I2cId::base));
    bases.extend(UsartId::ALL.map(UsartId::base));

    let gates = [
        m::RCC_BASE + 0x48,
        m::RCC_BASE + 0x4c,
        m::RCC_BASE + 0x58,
        m::RCC_BASE + 0x5c,
        m::RCC_BASE + 0x60,
    ];
    let resets = [
        m::RCC_BASE + 0x28,
        m::RCC_BASE + 0x2c,
        m::RCC_BASE + 0x38,
        m::RCC_BASE + 0x3c,
        m::RCC_BASE + 0x40,
    ];
    for a in gates {
        sys.bus.write32(&(), a, u32::MAX).unwrap();
    }
    let mut operation = support::operations(bases, &gates, &resets);
    for step in 0..2048 {
        let dt = operation(&mut sys.bus);
        if dt != 0 {
            sys.tick.0 += dt;
            sys.bus.set_now(sys.tick);
        }
        full.tick = sys.tick;
        full.bus = sys.bus.clone();
        mimop::state::RestoreState::rebuild_caches(&mut full.bus);
        assert_eq!(
            sys.bus.next_event(),
            full.bus.next_event(),
            "deadline at {step}"
        );
        sys.sample_irq_lines();
        full.sample_irq_lines();
        for irq in 0..crate::nvic::IRQ_COUNT {
            assert_eq!(
                sys.scs.nvic.line_level(irq),
                full.scs.nvic.line_level(irq),
                "IRQ {irq} at {step}"
            );
        }
    }
}
