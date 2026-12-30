use super::network::Network;
use super::*;
use mimop_core::board_io::I2cTransfer;

fn request(write: Vec<u8>, read: u32) -> I2cTransfer {
    I2cTransfer {
        bus: 0,
        address: 0x55,
        write,
        read,
        restart: true,
        hz: 100,
    }
}
fn target() -> I2c {
    let mut t = I2c::new();
    t.write(IC_CON, CON_STOP_DET_IFADDRESSED | CON_RX_FIFO_FULL_HLD_CTRL);
    t.write(IC_ENABLE, ENABLE_EN);
    t
}

#[test]
fn target_stretches_until_clear_and_data() {
    let mut n = Network::default();
    let (mut t, mut other) = (target(), I2c::new());
    n.input(0, 100, request(vec![7], 1)).unwrap();
    n.sync(29, 0, &mut t, &mut other);
    assert_eq!(n.due(), u64::MAX);
    assert_eq!(t.read(IC_STATUS) & STATUS_SLV_ACTIVITY, STATUS_SLV_ACTIVITY);
    assert_eq!(t.read_data_cmd(), 7);
    assert_eq!(t.read_clear(IC_CLR_RESTART_DET), 1);
    assert_eq!(t.read_clear(IC_CLR_RD_REQ), 1);
    n.sync(40, 0, &mut t, &mut other);
    assert_eq!(n.due(), u64::MAX);
    t.write(IC_DATA_CMD, 42);
    t.write(IC_DATA_CMD, 43);
    n.sync(50, 0, &mut t, &mut other);
    assert_eq!(n.due(), 59);
    n.sync(60, 0, &mut t, &mut other);
    assert_eq!(t.read_clear(IC_CLR_RX_DONE), 1);
    assert_eq!(t.read_clear(IC_CLR_STOP_DET), 1);
    assert_eq!(t.read(IC_STATUS) & STATUS_SLV_ACTIVITY, 0);
    let result = n.result().unwrap();
    assert_eq!(result.bytes, [42]);
    assert_eq!(result.acks, [true; 3]);
    assert_eq!(t.tx_level(), 0);
    assert_eq!(t.read_clear(IC_CLR_TX_ABRT), 1);
    t.write(IC_DATA_CMD, 44);
    n.input(61, 100, request(vec![], 1)).unwrap();
    n.sync(71, 0, &mut t, &mut other);
    assert_eq!(
        t.tx_abrt_source,
        ABRT_SLVFLUSH_TXFIFO | (1 << TX_FLUSH_SHIFT)
    );
}

#[test]
fn full_target_holds_until_fifo_pop() {
    let mut n = Network::default();
    let (mut t, mut other) = (target(), I2c::new());
    n.input(0, 100, request(vec![9; 17], 0)).unwrap();
    n.sync(200, 0, &mut t, &mut other);
    assert_eq!(t.rx_level(), 16);
    assert_eq!(n.due(), u64::MAX);
    t.read_data_cmd();
    n.sync(200, 0, &mut t, &mut other);
    n.sync(210, 0, &mut t, &mut other);
    assert_eq!(t.rx_level(), 16);
    assert_eq!(t.read_clear(IC_CLR_RX_OVER), 0);
    assert_eq!(n.result().unwrap().acks.len(), 18);
}

#[test]
fn timed_abort_and_command_block() {
    let mut n = Network::default();
    let (mut m, mut t) = (I2c::new(), target());
    n.wire([4, 5, 6, 7]).unwrap();
    m.write(IC_TAR, 0x55);
    m.write(IC_ENABLE, ENABLE_EN | ENABLE_TX_CMD_BLOCK);
    m.write(IC_DATA_CMD, 7);
    m.write(IC_DATA_CMD, 8);
    n.sync(0, 0xf0, &mut m, &mut t);
    assert_eq!(n.due(), u64::MAX);
    m.write(IC_ENABLE, ENABLE_EN);
    n.sync(0, 0xf0, &mut m, &mut t);
    n.sync(200, 0xf0, &mut m, &mut t);
    m.write(IC_ENABLE, ENABLE_EN | ENABLE_ABORT);
    n.sync(379, 0xf0, &mut m, &mut t);
    assert_eq!(m.read(IC_ENABLE) & ENABLE_ABORT, ENABLE_ABORT);
    assert_eq!(t.read_data_cmd(), 7);
    n.sync(380, 0xf0, &mut m, &mut t);
    assert_eq!(m.tx_abrt_source, ABRT_USER_ABRT | (1 << TX_FLUSH_SHIFT));
    assert_eq!(m.read_clear(IC_CLR_STOP_DET), 1);
}

#[test]
fn nack_source_and_addressed_stop_require_both_wires() {
    for (pins, source) in [(0x70, ABRT_7B_ADDR_NOACK), (0xf0, ABRT_TXDATA_NOACK)] {
        let mut n = Network::default();
        n.wire([4, 5, 6, 7]).unwrap();
        let (mut m, mut t) = (I2c::new(), target());
        t.write(IC_ENABLE, 0);
        t.write(IC_SLV_DATA_NACK_ONLY, 1);
        t.write(IC_ENABLE, ENABLE_EN);
        m.write(IC_ENABLE, ENABLE_EN);
        m.write(IC_DATA_CMD, CMD_STOP | 3);
        n.sync(0, pins, &mut m, &mut t);
        n.sync(400, pins, &mut m, &mut t);
        assert_eq!(m.tx_abrt_source & 0xffff, source);
        assert_eq!(m.read_clear(IC_CLR_TX_ABRT), 1);
        assert_eq!(t.rx_level(), 0);
        assert_eq!(t.read_clear(IC_CLR_STOP_DET), u32::from(pins == 0xf0));
    }
}

#[test]
fn unmatched_address_and_overflow_without_hold() {
    let mut n = Network::default();
    let (mut t, mut b) = (target(), I2c::new());
    n.input(
        0,
        100,
        I2cTransfer {
            address: 23,
            ..request(vec![7], 0)
        },
    )
    .unwrap();
    n.sync(20, 0, &mut t, &mut b);
    assert_eq!(n.result().unwrap().acks, [false]);
    assert_eq!(t.read_clear(IC_CLR_STOP_DET), 0);
    t.write(IC_ENABLE, 0);
    t.write(IC_CON, 0);
    t.write(IC_DMA_CR, DMA_RDMAE);
    t.write(IC_DMA_RDLR, 1);
    t.write(IC_RX_TL, 1);
    t.write(IC_ENABLE, ENABLE_EN);
    n.input(20, 100, request(vec![7; 17], 0)).unwrap();
    n.sync(39, 0, &mut t, &mut b);
    assert!(!t.rx_dreq());
    assert_eq!(t.raw_intr_stat() & INT_RX_FULL, 0);
    n.sync(48, 0, &mut t, &mut b);
    assert!(t.rx_dreq());
    assert_ne!(t.raw_intr_stat() & INT_RX_FULL, 0);
    n.sync(220, 0, &mut t, &mut b);
    assert_eq!(t.read_clear(IC_CLR_RX_OVER), 1);
    assert_eq!(t.read_clear(IC_CLR_STOP_DET), 1);
}

#[test]
fn no_silent_arbitration_or_special_address() {
    for (reg, value, reason) in [
        (IC_CON, CON_RESET | CON_10BIT_MASTER, "10-bit"),
        (IC_TAR, TAR_SPECIAL, "general call"),
        (IC_TAR, TAR_SPECIAL | TAR_GC_OR_START, "START byte"),
        (IC_TAR, 23, "multiple masters"),
    ] {
        let mut n = Network::default();
        n.wire([4, 5, 6, 7]).unwrap();
        let (mut a, mut b) = (I2c::new(), I2c::new());
        a.write(reg, value);
        for m in [&mut a, &mut b] {
            m.write(IC_ENABLE, ENABLE_EN);
            m.write(IC_DATA_CMD, 1);
        }
        n.sync(0, 0xf0, &mut a, &mut b);
        assert!(n.unsupported.unwrap().contains(reason));
    }
}

#[test]
fn restored_read_hold_and_unplug() {
    use mimop_core::state::RestoreState;
    let mut n = Network::default();
    n.wire([4, 5, 6, 7]).unwrap();
    let (mut m, mut t) = (I2c::new(), target());
    m.write(IC_ENABLE, ENABLE_EN);
    m.write(IC_DATA_CMD, CMD_READ | CMD_STOP);
    n.sync(0, 0xf0, &mut m, &mut t);
    n.sync(190, 0xf0, &mut m, &mut t);
    assert_eq!(n.due(), u64::MAX);
    assert_ne!(t.raw_intr_stat() & INT_RD_REQ, 0);
    let bytes = postcard::to_allocvec(&(n, m, t)).unwrap();
    for mask in [0xf0, 0x70] {
        let (mut n, mut m, mut t): (Network, I2c, I2c) = postcard::from_bytes(&bytes).unwrap();
        n.validate_restored().unwrap();
        n.rebuild_caches();
        assert_eq!(n.due(), u64::MAX);
        n.sync(500, mask, &mut m, &mut t);
        if mask == 0xf0 {
            t.write(IC_DATA_CMD, 8);
            n.sync(500, mask, &mut m, &mut t);
            assert_eq!(n.due(), u64::MAX);
            t.read_clear(IC_CLR_RD_REQ);
            n.sync(500, mask, &mut m, &mut t);
        }
        n.sync(690, mask, &mut m, &mut t);
        assert_eq!(m.read_data_cmd(), if mask == 0xf0 { 8 } else { 255 });
        assert_eq!(t.read(IC_STATUS) & STATUS_SLV_ACTIVITY, 0);
    }
}

#[test]
fn abort_blocked_queue_never_sends_address() {
    let mut n = Network::default();
    let (mut m, mut t) = (I2c::new(), target());
    m.write(IC_ENABLE, ENABLE_EN | ENABLE_TX_CMD_BLOCK);
    m.write(IC_DATA_CMD, 3);
    m.write(IC_ENABLE, ENABLE_EN | ENABLE_TX_CMD_BLOCK | ENABLE_ABORT);
    n.sync(0, 0, &mut m, &mut t);
    n.sync(19, 0, &mut m, &mut t);
    assert_eq!(m.read_clear(IC_CLR_STOP_DET), 1);
    assert_eq!(m.tx_abrt_source, ABRT_USER_ABRT | (1 << TX_FLUSH_SHIFT));
}
