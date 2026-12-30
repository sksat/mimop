use mimop_core::time::Tick;
use mimop_stm32_common::ip::usart_v2::{UsartV2, UsartV2Capabilities, UsartV2Instance, bit, reg};
use proptest::prelude::*;
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum Id {
    Full,
}
impl UsartV2Instance for Id {
    fn capabilities(self) -> UsartV2Capabilities {
        UsartV2Capabilities::FULL
    }
}
fn run(
    parts: &[u64],
    rx: &[(u64, u16)],
) -> (Vec<mimop_stm32_common::ip::serial::TxFrame>, Vec<u32>, u32) {
    let mut u = UsartV2::new(Id::Full);
    u.write(reg::BRR, 16, !0, Tick(0));
    u.write(
        reg::CR1,
        bit::CR1_UE | bit::CR1_TE | bit::CR1_RE | bit::CR1_FIFOEN,
        !0,
        Tick(0),
    );
    u.write(reg::TDR, 0x41, !0, Tick(0));
    u.write(reg::TDR, 0x42, !0, Tick(1));
    for &(at, data) in rx {
        u.push_rx(data, Tick(at));
    }
    let mut parts = parts.to_vec();
    parts.push(2000);
    parts.sort();
    for p in parts {
        u.sync(Tick(p));
    }
    let status = u.read(reg::ISR, Tick(2000));
    let mut data = Vec::new();
    while u.read(reg::ISR, Tick(2000)) & bit::ISR_RXFNE != 0 {
        data.push(u.read(reg::RDR, Tick(2000)));
    }
    (u.take_tx(), data, status)
}
proptest! {
    #[test]
    fn tx_rx_sync_partition_invariance(parts in proptest::collection::vec(0u64..2000, 0..30), rx in proptest::collection::vec((0u64..500, any::<u8>()), 0..8)) {
        let rx: Vec<_> = rx.into_iter().map(|(t, d)| (t, u16::from(d))).collect();
        prop_assert_eq!(run(&parts, &rx), run(&[], &rx));
    }
}
