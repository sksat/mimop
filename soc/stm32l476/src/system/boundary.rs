use super::*;
use crate::{gpio::PortId, i2c::I2cId, memory_map as m, spi::SpiId, tim::TimId, usart::UsartId};
#[test]
fn boundary_caches_match_full_rebuild() {
    let mut sys = Stm32l476System::new(true);
    let mut full = Stm32l476System::new(true);
    let mut seed = 0x91bc_002du32;
    let mut random = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    let mut bases = vec![
        m::DMA1_BASE,
        m::DMA2_BASE,
        m::ADC1_BASE,
        m::ADC_COMMON_BASE,
        m::SYSCFG_BASE,
        m::FLASH_INTERFACE_BASE,
        0x50000000,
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
    for step in 0..2048 {
        match random() % 64 {
            0 => {
                let a = gates[random() as usize % gates.len()];
                let _ = sys.bus.write32(&(), a, random() | random());
            }
            1 => {
                let a = resets[random() as usize % resets.len()];
                let _ = sys.bus.write32(&(), a, random() & random());
                let _ = sys.bus.write32(&(), a, 0);
            }
            2..=16 => {
                sys.tick.0 += u64::from(random() % 512);
                sys.bus.set_now(sys.tick);
            }
            _ => {
                let a = bases[random() as usize % bases.len()] + (random() % 16) * 4;
                if random() & 3 == 0 {
                    let _ = sys.bus.read32(&(), a);
                } else {
                    let v = if random() & 1 == 0 {
                        random() & 255
                    } else {
                        random()
                    };
                    let _ = sys.bus.write32(&(), a, v);
                }
            }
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
