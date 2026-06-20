//! Property-based tests for the I2C (DW_apb_i2c) model: state-machine
//! invariants under random action sequences, plus FIFO round-trip properties.

use proptest::prelude::*;

use essiun_rp2040::i2c::I2c;

// Register offsets.
const IC_DATA_CMD: u32 = 0x10;
const IC_INTR_MASK: u32 = 0x30;
const IC_RAW_INTR_STAT: u32 = 0x34;
const IC_RX_TL: u32 = 0x38;
const IC_TX_TL: u32 = 0x3c;
const IC_CLR_INTR: u32 = 0x40;
const IC_ENABLE: u32 = 0x6c;
const IC_STATUS: u32 = 0x70;
const IC_TXFLR: u32 = 0x74;
const IC_RXFLR: u32 = 0x78;
const IC_INTR_STAT: u32 = 0x2c;

// IC_STATUS flags.
const STATUS_TFNF: u32 = 1 << 1;
const STATUS_TFE: u32 = 1 << 2;
const STATUS_RFNE: u32 = 1 << 3;
const STATUS_RFF: u32 = 1 << 4;

// IC_DATA_CMD CMD bit.
const CMD_READ: u32 = 1 << 8;

const FIFO_DEPTH: usize = 16;

#[derive(Debug, Clone)]
enum Action {
    WriteCmd(u8),
    ReadCmd,
    ReadData,
    ServiceRead(u8),
    InjectRx(u8),
    DrainTx,
    SetMask(u32),
    ClearIntr,
    SetRxTl(u8),
    SetTxTl(u8),
}

fn arb_action() -> impl Strategy<Value = Action> {
    prop_oneof![
        any::<u8>().prop_map(Action::WriteCmd),
        Just(Action::ReadCmd),
        Just(Action::ReadData),
        any::<u8>().prop_map(Action::ServiceRead),
        any::<u8>().prop_map(Action::InjectRx),
        Just(Action::DrainTx),
        (0u32..=0xFFF).prop_map(Action::SetMask),
        Just(Action::ClearIntr),
        any::<u8>().prop_map(Action::SetRxTl),
        any::<u8>().prop_map(Action::SetTxTl),
    ]
}

fn apply(i2c: &mut I2c, action: &Action) {
    match action {
        Action::WriteCmd(b) => i2c.write(IC_DATA_CMD, *b as u32),
        Action::ReadCmd => i2c.write(IC_DATA_CMD, CMD_READ),
        Action::ReadData => {
            i2c.read_data_cmd();
        }
        Action::ServiceRead(b) => {
            i2c.service_read(*b);
        }
        Action::InjectRx(b) => i2c.inject_rx(*b),
        Action::DrainTx => {
            i2c.drain_tx();
        }
        Action::SetMask(m) => i2c.write(IC_INTR_MASK, *m),
        Action::ClearIntr => {
            i2c.read_clear(IC_CLR_INTR);
        }
        Action::SetRxTl(t) => i2c.write(IC_RX_TL, *t as u32),
        Action::SetTxTl(t) => i2c.write(IC_TX_TL, *t as u32),
    }
}

proptest! {
    /// IC_STATUS flags are always self-consistent and the FIFO levels never
    /// exceed the FIFO depth.
    #[test]
    fn status_and_levels_consistent(actions in prop::collection::vec(arb_action(), 0..80)) {
        let mut i2c = I2c::new();
        i2c.write(IC_ENABLE, 1);

        for action in &actions {
            apply(&mut i2c, action);

            let tx = i2c.read(IC_TXFLR) as usize;
            let rx = i2c.read(IC_RXFLR) as usize;
            prop_assert!(tx <= FIFO_DEPTH, "TXFLR {} exceeds depth", tx);
            prop_assert!(rx <= FIFO_DEPTH, "RXFLR {} exceeds depth", rx);

            let s = i2c.read(IC_STATUS);
            // TFE implies TFNF (empty implies not full).
            if s & STATUS_TFE != 0 {
                prop_assert!(s & STATUS_TFNF != 0, "TFE set but TFNF clear: {:#X}", s);
            }
            // TFE set iff TX level 0.
            prop_assert_eq!(s & STATUS_TFE != 0, tx == 0, "TFE vs TXFLR mismatch");
            // RFF implies RFNE (full implies not empty).
            if s & STATUS_RFF != 0 {
                prop_assert!(s & STATUS_RFNE != 0, "RFF set but RFNE clear: {:#X}", s);
            }
            // RFNE set iff RX level > 0.
            prop_assert_eq!(s & STATUS_RFNE != 0, rx > 0, "RFNE vs RXFLR mismatch");
        }
    }

    /// IC_INTR_STAT always equals IC_RAW_INTR_STAT & IC_INTR_MASK.
    #[test]
    fn intr_stat_equals_raw_and_mask(actions in prop::collection::vec(arb_action(), 0..80)) {
        let mut i2c = I2c::new();
        i2c.write(IC_ENABLE, 1);

        for action in &actions {
            apply(&mut i2c, action);
            let raw = i2c.read(IC_RAW_INTR_STAT);
            let mask = i2c.read(IC_INTR_MASK);
            let stat = i2c.read(IC_INTR_STAT);
            prop_assert_eq!(stat, raw & mask,
                "INTR_STAT ({:#X}) != RAW ({:#X}) & MASK ({:#X})", stat, raw, mask);
        }
    }

    /// A sequence of write commands (up to FIFO depth) drains in FIFO order.
    #[test]
    fn write_commands_preserve_order(bytes in prop::collection::vec(any::<u8>(), 1..=FIFO_DEPTH)) {
        let mut i2c = I2c::new();
        i2c.write(IC_ENABLE, 1);

        for &b in &bytes {
            i2c.write(IC_DATA_CMD, b as u32);
        }
        let drained: Vec<u8> = i2c.drain_tx().into_iter().map(|t| t.data).collect();
        prop_assert_eq!(drained, bytes, "TX FIFO must preserve write order");
    }

    /// Read requests serviced in order populate the RX FIFO in order, and
    /// IC_DATA_CMD reads pop them back in the same order.
    #[test]
    fn read_roundtrip_preserves_order(bytes in prop::collection::vec(any::<u8>(), 1..=FIFO_DEPTH)) {
        let mut i2c = I2c::new();
        i2c.write(IC_ENABLE, 1);

        // Queue one read command per byte.
        for _ in &bytes {
            i2c.write(IC_DATA_CMD, CMD_READ);
        }
        prop_assert_eq!(i2c.pending_reads(), bytes.len());

        // Device services them in order.
        for &b in &bytes {
            prop_assert!(i2c.service_read(b));
        }
        // Pop them back via IC_DATA_CMD reads.
        let mut got = Vec::new();
        for _ in &bytes {
            got.push(i2c.read_data_cmd() as u8);
        }
        prop_assert_eq!(got, bytes, "read responses must come back in order");
    }

    /// The combined TX FIFO (writes + read requests) never exceeds the depth;
    /// overflow entries are dropped.
    #[test]
    fn tx_fifo_capacity_bounded(n in 1usize..=40) {
        let mut i2c = I2c::new();
        i2c.write(IC_ENABLE, 1);
        for i in 0..n {
            if i % 2 == 0 {
                i2c.write(IC_DATA_CMD, (i & 0xFF) as u32);
            } else {
                i2c.write(IC_DATA_CMD, CMD_READ);
            }
        }
        prop_assert!(i2c.tx_level() <= FIFO_DEPTH, "TX level {} exceeds depth", i2c.tx_level());
    }
}
