fn route_pa2(bus: &mut Stm32f411Bus) {
    use essiun_stm32f411::gpio::PortId;
    bus.write32(&(), m::RCC_BASE + 0x30, 1).unwrap();
    bus.write32(&(), m::GPIOA_BASE, 0xa800_0020).unwrap();
    bus.write32(&(), m::GPIOA_BASE + 0x20, 7 << 8).unwrap();
    assert!(bus.take_tx_on_pin(PortId::A, 2).is_empty());
}

use essiun_core::bus::BusAccessor;
use essiun_stm32f411::{bus::Stm32f411Bus, memory_map as m};
#[test]
fn gpio_reset_keeps_external_pc13_level() {
    use essiun_stm32f411::gpio::{PortId, reg};
    let mut b = Stm32f411Bus::new(None);
    b.gpio_mut(PortId::C).set_external(13, Some(true));
    b.write32(&(), m::RCC_BASE + 0x30, 1 << 2).unwrap();
    b.write32(&(), m::GPIOC_BASE + reg::MODER, 1 << 26).unwrap();
    b.write32(&(), m::RCC_BASE + 0x10, 1 << 2).unwrap();
    b.write32(&(), m::RCC_BASE + 0x10, 0).unwrap();
    assert_eq!(b.read32(&(), m::GPIOC_BASE + reg::MODER).unwrap(), 0);
    assert_eq!(
        b.read32(&(), m::GPIOC_BASE + reg::IDR).unwrap() & (1 << 13),
        1 << 13
    );
}

#[test]
fn reset_holds_gpio_and_gate_masks_it() {
    let mut b = Stm32f411Bus::new(None);
    b.write32(&(), m::GPIOA_BASE, 1).unwrap();
    assert_eq!(b.read32(&(), m::GPIOA_BASE).unwrap(), 0);
    b.write32(&(), m::RCC_BASE + 0x30, 1).unwrap();
    assert_eq!(b.read32(&(), m::GPIOA_BASE).unwrap(), 0xa800_0000);
    b.write32(&(), m::GPIOA_BASE, 1).unwrap();
    b.write32(&(), m::RCC_BASE + 0x10, 1).unwrap();
    assert_eq!(b.read32(&(), m::GPIOA_BASE).unwrap(), 0);
    b.write32(&(), m::RCC_BASE + 0x10, 0).unwrap();
    assert_eq!(b.read32(&(), m::GPIOA_BASE).unwrap(), 0xa800_0000)
}
#[test]
fn subword_sram_and_gpio_lanes() {
    let mut b = Stm32f411Bus::new(None);
    b.write16(&(), m::SRAM_BASE, 0x1234).unwrap();
    assert_eq!(b.read8(&(), m::SRAM_BASE + 1).unwrap(), 0x12);
    b.write32(&(), m::RCC_BASE + 0x30, 1).unwrap();
    b.write8(&(), m::GPIOA_BASE + 0x18, 1 << 5).unwrap();
    assert_ne!(b.read32(&(), m::GPIOA_BASE + 0x14).unwrap() & (1 << 5), 0)
}

#[test]
fn usart_gate_and_apb_divider_from_rcc() {
    use essiun_core::time::Tick;

    let mut b = Stm32f411Bus::new(None);
    route_pa2(&mut b);
    b.write32(&(), m::USART2_BASE + 8, 10).unwrap();
    assert_eq!(b.read32(&(), m::USART2_BASE).unwrap(), 0);
    b.write32(&(), m::RCC_BASE + 0x40, 1 << 17).unwrap();
    b.write32(&(), m::RCC_BASE + 8, 4 << 10).unwrap();
    b.write32(&(), m::USART2_BASE + 8, 10).unwrap();
    b.write32(&(), m::USART2_BASE + 12, 0x2008).unwrap();
    b.write32(&(), m::USART2_BASE + 4, 0x41).unwrap();
    b.set_now(Tick(400));
    assert_eq!(
        b.take_tx_on_pin(essiun_stm32f411::gpio::PortId::A, 2)[0].end,
        Tick(400)
    );
}

#[test]
fn rcc_gate_stalls_queued_usart_tx() {
    use essiun_core::time::Tick;
    use essiun_stm32f411::usart::{bit, reg};
    let mut b = Stm32f411Bus::new(None);
    route_pa2(&mut b);
    b.write32(&(), m::RCC_BASE + 0x40, 1 << 17).unwrap();
    b.write32(&(), m::USART2_BASE + reg::BRR, 10).unwrap();
    b.write32(&(), m::USART2_BASE + reg::CR1, bit::CR1_UE | bit::CR1_TE)
        .unwrap();
    b.set_now(Tick(100));
    b.write32(&(), m::USART2_BASE + reg::DR, b'A' as u32)
        .unwrap();
    b.set_now(Tick(120));
    b.write32(&(), m::USART2_BASE + reg::DR, b'B' as u32)
        .unwrap();
    b.set_now(Tick(150));
    b.write32(&(), m::RCC_BASE + 0x40, 0).unwrap();
    b.set_now(Tick(300));
    let completed = b.take_tx_on_pin(essiun_stm32f411::gpio::PortId::A, 2);
    assert_eq!(
        completed
            .iter()
            .map(|f| (f.data, f.end))
            .collect::<Vec<_>>(),
        [(b'A' as u16, Tick(200))]
    );
    assert_eq!(b.next_event(), None);
    b.write32(&(), m::RCC_BASE + 0x40, 1 << 17).unwrap();
    b.set_now(Tick(400));
    assert_eq!(
        b.take_tx_on_pin(essiun_stm32f411::gpio::PortId::A, 2)[0].end,
        Tick(400)
    );
}

#[test]
fn usart_dr_writes_require_data_lanes() {
    use essiun_core::time::Tick;
    use essiun_stm32f411::usart::{bit, reg};

    let mut b = Stm32f411Bus::new(None);
    route_pa2(&mut b);
    let dr = m::USART2_BASE + reg::DR;
    b.write32(&(), m::RCC_BASE + 0x40, 1 << 17).unwrap();
    b.write32(&(), m::USART2_BASE + reg::BRR, 10).unwrap();
    b.write32(&(), m::USART2_BASE + reg::CR1, 0x3008).unwrap();
    b.set_now(Tick(110));
    assert_ne!(b.read32(&(), m::USART2_BASE).unwrap() & bit::SR_TC, 0);

    b.write8(&(), dr + 2, 0xff).unwrap();
    b.write8(&(), dr + 3, 0xff).unwrap();
    assert_eq!(
        b.read32(&(), m::USART2_BASE).unwrap() & (bit::SR_TXE | bit::SR_TC),
        bit::SR_TXE | bit::SR_TC
    );
    assert_eq!(b.next_event(), None);

    b.write8(&(), dr, 0xa5).unwrap();
    b.set_now(Tick(220));
    assert_eq!(
        b.take_tx_on_pin(essiun_stm32f411::gpio::PortId::A, 2)[0].data,
        0xa5
    );
    b.write16(&(), dr, 0x1ab).unwrap();
    b.set_now(Tick(330));
    assert_eq!(
        b.take_tx_on_pin(essiun_stm32f411::gpio::PortId::A, 2)[0].data,
        0x1ab
    );
}

#[test]
fn probe_matches_real_access_errors_for_all_widths() {
    use essiun_core::bus::{AccessWidth, BusAccessKind};
    for address in [
        0,
        m::FLASH_BASE,
        m::SRAM_BASE,
        m::GPIOA_BASE,
        m::RCC_BASE,
        m::DBGMCU_BASE,
        m::DBGMCU_BASE + 0x10,
        0xe000_e000,
        0xdead_beef,
        1,
        m::SRAM_BASE + 1,
    ] {
        for width in [AccessWidth::Byte, AccessWidth::HalfWord, AccessWidth::Word] {
            for kind in [BusAccessKind::Read, BusAccessKind::Write] {
                let mut b = Stm32f411Bus::new(None);
                let expected = b.probe(&(), address, width, kind);
                let actual = match (width, kind) {
                    (AccessWidth::Byte, BusAccessKind::Read) => b.read8(&(), address).map(|_| ()),
                    (AccessWidth::HalfWord, BusAccessKind::Read) => {
                        b.read16(&(), address).map(|_| ())
                    }
                    (AccessWidth::Word, BusAccessKind::Read) => b.read32(&(), address).map(|_| ()),
                    (AccessWidth::Byte, BusAccessKind::Write) => b.write8(&(), address, 0),
                    (AccessWidth::HalfWord, BusAccessKind::Write) => b.write16(&(), address, 0),
                    (AccessWidth::Word, BusAccessKind::Write) => b.write32(&(), address, 0),
                };
                assert_eq!(expected, actual, "{address:#x} {width:?} {kind:?}");
            }
        }
    }
}

#[test]
fn usart_reset_holds_registers_and_restores_power_on_flags() {
    let mut b = Stm32f411Bus::new(None);
    b.write32(&(), m::RCC_BASE + 0x40, 1 << 17).unwrap();
    b.write32(&(), m::USART2_BASE + 8, 139).unwrap();
    b.write32(&(), m::RCC_BASE + 0x20, 1 << 17).unwrap();
    assert_eq!(b.read32(&(), m::USART2_BASE), Ok(0));
    b.write32(&(), m::USART2_BASE + 8, 1).unwrap();
    b.write32(&(), m::RCC_BASE + 0x20, 0).unwrap();
    assert_eq!(b.read32(&(), m::USART2_BASE + 8), Ok(0));
    assert_eq!(b.read32(&(), m::USART2_BASE), Ok(0xc0));
}

#[test]
fn reserved_mmio_offsets_read_zero_and_ignore_writes() {
    let mut b = Stm32f411Bus::new(None);
    b.write32(&(), m::RCC_BASE + 0x18, !0).unwrap();
    assert_eq!(b.read32(&(), m::RCC_BASE + 0x18), Ok(0));
    b.write32(&(), m::FLASH_INTERFACE_BASE + 0x1c, !0).unwrap();
    assert_eq!(b.read32(&(), m::FLASH_INTERFACE_BASE + 0x1c), Ok(0));
    b.write32(&(), m::RCC_BASE + 0x30, 1).unwrap();
    b.write32(&(), m::GPIOA_BASE + 0x28, !0).unwrap();
    assert_eq!(b.read32(&(), m::GPIOA_BASE + 0x28), Ok(0));
}

#[test]
fn mutable_rcc_accessor_propagates_clock_changes() {
    use essiun_core::time::Tick;

    let mut b = Stm32f411Bus::new(None);
    route_pa2(&mut b);
    b.rcc_mut().write(0x40, 1 << 17, !0);
    b.rcc_mut().write(8, 4 << 10, !0);
    b.write32(&(), m::USART2_BASE + 8, 10).unwrap();
    b.write32(&(), m::USART2_BASE + 12, 0x2008).unwrap();
    b.write32(&(), m::USART2_BASE + 4, 0x41).unwrap();
    b.set_now(Tick(400));
    assert_eq!(
        b.take_tx_on_pin(essiun_stm32f411::gpio::PortId::A, 2)[0].end,
        Tick(400)
    );
}

#[test]
fn mutable_rcc_accessor_observes_reset_pulse_within_one_guard() {
    let mut b = Stm32f411Bus::new(None);
    b.write32(&(), m::RCC_BASE + 0x30, 1).unwrap();
    b.write32(&(), m::GPIOA_BASE, 1).unwrap();
    {
        let mut r = b.rcc_mut();
        r.write(0x10, 1, !0);
        r.write(0x10, 0, !0);
    }
    assert_eq!(b.read32(&(), m::GPIOA_BASE), Ok(0xa800_0000));
}

#[test]
fn subword_lckr_read_aborts_lock_handshake() {
    let mut b = Stm32f411Bus::new(None);
    b.write32(&(), m::RCC_BASE + 0x30, 1).unwrap();
    let lckr = m::GPIOA_BASE + 0x1c;
    for value in [0x10001, 1, 0x10001] {
        b.write32(&(), lckr, value).unwrap();
    }
    b.read8(&(), lckr).unwrap();
    assert_eq!(b.read32(&(), lckr).unwrap() & (1 << 16), 0);
}

#[test]
fn usart_reset_keeps_completed_output_and_wire_input() {
    use essiun_core::time::Tick;
    use essiun_stm32f411::usart::{UsartId, bit, reg};
    let mut b = Stm32f411Bus::new(None);
    route_pa2(&mut b);
    b.write32(&(), m::RCC_BASE + 0x40, 1 << 17).unwrap();
    b.write32(&(), m::USART2_BASE + reg::BRR, 10).unwrap();
    b.write32(&(), m::USART2_BASE + reg::CR1, bit::CR1_UE | bit::CR1_TE)
        .unwrap();
    b.write32(&(), m::USART2_BASE + reg::DR, 0x41).unwrap();
    b.usart_mut(UsartId::Two).push_rx(0x55, Tick(1100));
    b.set_now(Tick(1000));
    b.write32(&(), m::RCC_BASE + 0x20, 1 << 17).unwrap();
    assert_eq!(
        b.take_tx_on_pin(essiun_stm32f411::gpio::PortId::A, 2)[0].data,
        0x41
    );
    b.write32(&(), m::RCC_BASE + 0x20, 0).unwrap();
    b.write32(&(), m::USART2_BASE + reg::BRR, 10).unwrap();
    b.write32(&(), m::USART2_BASE + reg::CR1, bit::CR1_UE | bit::CR1_RE)
        .unwrap();
    b.set_now(Tick(1200));
    assert_eq!(b.read32(&(), m::USART2_BASE + reg::DR).unwrap(), 0x55);
}

#[test]
fn every_rcc_peripheral_id_targets_its_own_block() {
    use essiun_stm32f411::{gpio::PortId, rcc::PeripheralId, usart::UsartId};
    for id in PeripheralId::ALL {
        match id.block() {
            essiun_stm32f411::rcc::PeripheralBlock::Dma(index) => {
                assert_eq!(
                    id,
                    if index == 0 {
                        PeripheralId::Dma1
                    } else {
                        PeripheralId::Dma2
                    }
                );
            }
            essiun_stm32f411::rcc::PeripheralBlock::Gpio(port) => {
                assert_eq!(port.peripheral_id(), id);
            }
            essiun_stm32f411::rcc::PeripheralBlock::Spi(spi) => assert_eq!(spi.peripheral_id(), id),
            essiun_stm32f411::rcc::PeripheralBlock::I2c(i2c) => assert_eq!(i2c.peripheral_id(), id),
            essiun_stm32f411::rcc::PeripheralBlock::Usart(usart) => {
                assert_eq!(usart.peripheral_id(), id);
            }
            essiun_stm32f411::rcc::PeripheralBlock::Syscfg => {
                assert_eq!(id, PeripheralId::Syscfg);
            }
            essiun_stm32f411::rcc::PeripheralBlock::Adc1 => {
                assert_eq!(id, PeripheralId::Adc1);
            }
            essiun_stm32f411::rcc::PeripheralBlock::Pwr => {
                assert_eq!(id, PeripheralId::Pwr);
            }
            essiun_stm32f411::rcc::PeripheralBlock::Tim(tim) => {
                assert!(matches!(
                    tim,
                    essiun_stm32f411::tim::TimId::One
                        | essiun_stm32f411::tim::TimId::Two
                        | essiun_stm32f411::tim::TimId::Three
                        | essiun_stm32f411::tim::TimId::Four
                        | essiun_stm32f411::tim::TimId::Five
                        | essiun_stm32f411::tim::TimId::Nine
                        | essiun_stm32f411::tim::TimId::Ten
                        | essiun_stm32f411::tim::TimId::Eleven
                ));
            }
        }
    }
    assert_eq!(
        PortId::ALL.len() + UsartId::ALL.len() + 5 + 3 + 1 + 1 + 1 + 8 + 2,
        PeripheralId::ALL.len()
    );
}

#[test]
fn flash_alias_probe_and_program_error() {
    use essiun_core::bus::{AccessWidth, BusAccessKind, BusError};
    let mut b = Stm32f411Bus::new(None);
    b.load_flash(0, &[1, 2, 3, 4]);
    assert_eq!(b.read32(&(), 0), Ok(0x0403_0201));
    assert_eq!(b.read32(&(), m::FLASH_BASE), Ok(0x0403_0201));
    assert_eq!(
        b.probe(&(), 0xdead_beef, AccessWidth::Word, BusAccessKind::Read),
        b.read32(&(), 0xdead_beef).map(|_| ())
    );
    assert_eq!(
        b.read32(&(), 1),
        Err(BusError::Alignment {
            address: 1,
            width: AccessWidth::Word
        })
    );
    b.write32(&(), m::FLASH_BASE, 0).unwrap();
    assert_ne!(
        b.read32(&(), m::FLASH_INTERFACE_BASE + 0xc).unwrap() & (1 << 7),
        0
    );
}
