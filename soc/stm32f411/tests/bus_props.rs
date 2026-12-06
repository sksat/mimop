use essiun_core::{bus::BusAccessor, time::Tick};
use essiun_stm32f411::{
    bus::Stm32f411Bus,
    memory_map as m,
    usart::{UsartId, bit, reg},
};
use proptest::prelude::*;

fn run(ops: &[(u8, u8)], fine: bool) -> (Vec<essiun_stm32f411::usart::TxFrame>, [u32; 5]) {
    let mut bus = Stm32f411Bus::new(None);
    bus.write32(&(), m::RCC_BASE + 0x30, 1).unwrap();
    bus.write32(&(), m::GPIOA_BASE, 0xa800_0020).unwrap();
    bus.write32(&(), m::GPIOA_BASE + 0x20, 7 << 8).unwrap();
    bus.write32(&(), m::RCC_BASE + 0x40, 1 << 17).unwrap();
    bus.write32(&(), m::USART2_BASE + reg::BRR, 10).unwrap();
    bus.write32(
        &(),
        m::USART2_BASE + reg::CR1,
        bit::CR1_UE | bit::CR1_TE | bit::CR1_RE,
    )
    .unwrap();
    let mut now = 0;
    for &(delay, op) in ops {
        let target = now + delay as u64 + 1;
        if fine {
            for tick in now + 1..=target {
                bus.set_now(Tick(tick));
            }
        } else {
            while let Some(event) = bus.next_event() {
                if event > Tick(target) {
                    break;
                }
                bus.set_now(event);
                if event == Tick(target) {
                    break;
                }
            }
            bus.set_now(Tick(target));
        }
        now = target;
        match op % 6 {
            0 => bus.write32(&(), m::RCC_BASE + 0x40, 0).unwrap(),
            1 => bus.write32(&(), m::RCC_BASE + 0x40, 1 << 17).unwrap(),
            2 => {
                bus.write32(&(), m::RCC_BASE + 0x20, 1 << 17).unwrap();
                bus.write32(&(), m::RCC_BASE + 0x20, 0).unwrap();
                bus.write32(&(), m::USART2_BASE + reg::BRR, 10).unwrap();
                bus.write32(
                    &(),
                    m::USART2_BASE + reg::CR1,
                    bit::CR1_UE | bit::CR1_TE | bit::CR1_RE,
                )
                .unwrap();
            }
            3 => bus
                .write32(&(), m::RCC_BASE + 8, ((op as u32 >> 3) & 7) << 10)
                .unwrap(),
            4 => bus
                .write32(&(), m::USART2_BASE + reg::DR, op as u32)
                .unwrap(),
            _ => {
                bus.usart_mut(UsartId::Two)
                    .push_rx(op as u16, Tick(now + 1));
            }
        }
    }
    bus.set_now(Tick(now + 1000));
    let values = [
        bus.read32(&(), m::USART2_BASE + reg::SR).unwrap(),
        bus.read32(&(), m::USART2_BASE + reg::DR).unwrap(),
        bus.read32(&(), m::USART2_BASE + reg::BRR).unwrap(),
        bus.read32(&(), m::USART2_BASE + reg::CR1).unwrap(),
        bus.read32(&(), m::RCC_BASE + 8).unwrap(),
    ];
    (
        bus.take_tx_on_pin(essiun_stm32f411::gpio::PortId::A, 2),
        values,
    )
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]
    #[test]
    fn bus_event_jumps_match_cycle_steps(ops in proptest::collection::vec((0u8..10, any::<u8>()), 0..30)) {
        prop_assert_eq!(run(&ops, true), run(&ops, false));
    }
}
