use super::*;
use crate::{gpio::PortId, i2c::I2cId, memory_map as m, spi::SpiId, tim::TimId, usart::UsartId};
#[test]
fn boundary_caches_match_full_rebuild() {
    let mut sys = Stm32h743System::new(None);
    let mut full = Stm32h743System::new(None);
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
        0x40022000,
        0x58026000,
        m::SYSCFG_BASE,
        m::FLASH_INTERFACE_BASE,
        m::BDMA_BASE,
        0x52000000,
        m::EXTI_BASE,
        0x5000_3000,
        0x5800_4800,
        m::DBGMCU_BASE,
    ];
    bases.extend(PortId::ALL.map(PortId::base));
    bases.extend(TimId::ALL.map(TimId::base));
    bases.extend(SpiId::ALL.map(SpiId::base));
    bases.extend(I2cId::ALL.map(I2cId::base));
    bases.extend(UsartId::ALL.map(UsartId::base));

    let gates = [
        m::RCC_BASE + 0xd4,
        m::RCC_BASE + 0xd8,
        m::RCC_BASE + 0xdc,
        m::RCC_BASE + 0xe0,
        m::RCC_BASE + 0xe4,
        m::RCC_BASE + 0xe8,
        m::RCC_BASE + 0xec,
        m::RCC_BASE + 0xf0,
        m::RCC_BASE + 0xf4,
    ];
    let resets = [
        m::RCC_BASE + 0x7c,
        m::RCC_BASE + 0x80,
        m::RCC_BASE + 0x84,
        m::RCC_BASE + 0x88,
        m::RCC_BASE + 0x8c,
        m::RCC_BASE + 0x90,
        m::RCC_BASE + 0x94,
        m::RCC_BASE + 0x98,
        m::RCC_BASE + 0x9c,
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
                sys.bus.advance_to(sys.tick);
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
        let mut state = full.to_state().unwrap();
        state.bus = full.bus;
        mimop::state::RestoreState::rebuild_caches(&mut state);
        full.bus = state.bus;
        assert_eq!(
            sys.bus.next_event(),
            full.bus.next_event(),
            "deadline at {step}"
        );
        sys.sample_irq_lines(sys.cpu.pc());
        full.sample_irq_lines(full.cpu.pc());
        for irq in 0..crate::nvic::IRQ_COUNT {
            assert_eq!(
                sys.scs.nvic.line_level(irq),
                full.scs.nvic.line_level(irq),
                "IRQ {irq} at {step}"
            );
        }
    }
}
