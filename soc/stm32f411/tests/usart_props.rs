use essiun_core::time::Tick;
use essiun_stm32f411::{
    gpio::{GpioPort, PortId, reg as gpio_reg},
    usart::{TxFrame, Usart, bit, reg as usart_reg},
};
use proptest::prelude::*;

fn run_tx(parts: &[u64], data: u8) -> (Vec<TxFrame>, u32, Option<Tick>) {
    let mut usart = Usart::new();
    usart.write(usart_reg::BRR, 139, !0, Tick(0));
    usart.write(usart_reg::CR1, bit::CR1_UE | bit::CR1_TE, !0, Tick(0));
    usart.write(usart_reg::DR, data as u32, !0, Tick(0));

    let mut sorted = parts.to_vec();
    sorted.push(10_000);
    sorted.sort();
    for tick in sorted {
        usart.sync(Tick(tick));
    }

    let status = usart.read(usart_reg::SR, Tick(10_000));
    (usart.take_tx(), status, usart.next_event())
}

fn run_rx(events: &[(u64, u8)], parts: &[u64]) -> (u32, u32, Option<Tick>) {
    let mut usart = Usart::new();
    usart.write(usart_reg::BRR, 17, !0, Tick(0));
    usart.write(usart_reg::CR1, bit::CR1_UE | bit::CR1_RE, !0, Tick(0));

    let mut partitions = parts.to_vec();
    partitions.sort();
    for &(at, byte) in events {
        usart.push_rx(byte as u16, Tick(at));
    }
    for tick in partitions {
        usart.sync(Tick(tick));
    }
    usart.sync(Tick(10_000));
    let status = usart.read(usart_reg::SR, Tick(10_000));
    let data = usart.read(usart_reg::DR, Tick(10_000));
    (status, data, usart.next_event())
}

fn run_gated(
    events: &[(u64, u8)],
    gates: &[(u64, bool)],
    parts: &[u64],
) -> (Vec<TxFrame>, u32, u32, Option<Tick>) {
    let mut usart = Usart::new();
    usart.write(usart_reg::BRR, 10, !0, Tick(0));
    usart.write(
        usart_reg::CR1,
        bit::CR1_UE | bit::CR1_TE | bit::CR1_RE,
        !0,
        Tick(0),
    );
    usart.write(usart_reg::DR, 0x41, !0, Tick(0));
    usart.write(usart_reg::DR, 0x42, !0, Tick(10));
    for &(at, byte) in events {
        usart.push_rx(byte as u16, Tick(at));
    }
    let mut gates = gates.to_vec();
    gates.sort_by_key(|&(at, _)| at);
    let mut parts = parts.to_vec();
    parts.push(10_000);
    parts.sort();
    let mut index = 0;
    for tick in parts {
        while index < gates.len() && gates[index].0 <= tick {
            let (at, enabled) = gates[index];
            usart.set_clock_enabled(enabled, Tick(at));
            index += 1;
        }
        usart.sync(Tick(tick));
    }
    let status = usart.read(usart_reg::SR, Tick(10_000));
    let data = usart.read(usart_reg::DR, Tick(10_000));
    (usart.take_tx(), status, data, usart.next_event())
}

proptest! {
    #[test]
    fn tx_partition_invariance(
        parts in proptest::collection::vec(0u64..10_000, 0..40),
        data in any::<u8>(),
    ) {
        prop_assert_eq!(run_tx(&parts, data), run_tx(&[], data));
    }

    #[test]
    fn paced_rx_partition_invariance(
        events in proptest::collection::vec((0u64..500, any::<u8>()), 0..20),
        parts in proptest::collection::vec(0u64..10_000, 0..40),
    ) {
        prop_assert_eq!(run_rx(&events, &parts), run_rx(&events, &[]));
    }

    #[test]
    fn gated_tx_rx_partition_invariance(
        events in proptest::collection::vec((0u64..500, any::<u8>()), 0..20),
        gates in proptest::collection::vec((20u64..500, any::<bool>()), 0..20),
        parts in proptest::collection::vec(0u64..10_000, 0..40),
    ) {
        prop_assert_eq!(run_gated(&events, &gates, &parts), run_gated(&events, &gates, &[]));
    }

    #[test]
    fn bsrr_set_wins(odr in any::<u16>(), set in any::<u16>(), clear in any::<u16>()) {
        let mut gpio = GpioPort::new(PortId::C);
        gpio.write(gpio_reg::ODR, odr as u32, !0);
        gpio.write(gpio_reg::BSRR, (set as u32) | ((clear as u32) << 16), !0);
        prop_assert_eq!(gpio.read(gpio_reg::ODR) as u16, (odr & !clear) | set);
    }

    #[test]
    fn wrong_lock_pattern_does_not_lock(bits in 1u16..=u16::MAX) {
        let mut gpio = GpioPort::new(PortId::C);
        gpio.write(gpio_reg::LCKR, (1 << 16) | bits as u32, !0);
        gpio.write(gpio_reg::LCKR, 0, !0);
        gpio.write(gpio_reg::LCKR, (1 << 16) | bits as u32, !0);
        prop_assert_eq!(gpio.read(gpio_reg::LCKR) & (1 << 16), 0);
    }
}
