use super::network::Network;
use super::*;
use mimop::board_io::I2cTransfer;

/// SCL period after reset: HCNT 6 + SPKLEN 7 + 7 and LCNT 13 + 1.
const SCL: u64 = 34;
/// IC_SDA_SETUP after reset.
const SETUP: u64 = 0x64 - 1;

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
    assert_eq!(n.due(), 29 + network::HOST_TIMEOUT);
    assert_eq!(t.read(IC_STATUS) & STATUS_SLV_ACTIVITY, STATUS_SLV_ACTIVITY);
    assert_eq!(t.read_data_cmd(), 7);
    assert_eq!(t.read_clear(IC_CLR_RESTART_DET), 1);
    assert_eq!(t.read_clear(IC_CLR_RD_REQ), 1);
    n.sync(40, 0, &mut t, &mut other);
    assert_eq!(n.due(), 29 + network::HOST_TIMEOUT);
    t.write(IC_DATA_CMD, 42);
    t.write(IC_DATA_CMD, 43);
    n.sync(50, 0, &mut t, &mut other);
    assert_eq!(n.due(), 59 + SETUP);
    n.sync(60 + SETUP, 0, &mut t, &mut other);
    assert_eq!(t.read_clear(IC_CLR_RX_DONE), 1);
    assert_eq!(t.read_clear(IC_CLR_STOP_DET), 1);
    assert_eq!(t.read(IC_STATUS) & STATUS_SLV_ACTIVITY, 0);
    let result = n.result().unwrap();
    assert_eq!(result.bytes, [42]);
    assert_eq!(result.acks, [true; 3]);
    assert_eq!(t.tx_level(), 0);
    assert_eq!(t.read_clear(IC_CLR_TX_ABRT), 1);
    t.write(IC_DATA_CMD, 44);
    n.input(61 + SETUP, 100, request(vec![], 1)).unwrap();
    n.sync(71 + SETUP, 0, &mut t, &mut other);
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
    assert_eq!(n.due(), 154 + network::HOST_TIMEOUT);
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
    n.sync(11 * SCL, 0xf0, &mut m, &mut t);
    m.write(IC_ENABLE, ENABLE_EN | ENABLE_ABORT);
    n.sync(20 * SCL - 1, 0xf0, &mut m, &mut t);
    assert_eq!(m.read(IC_ENABLE) & ENABLE_ABORT, ENABLE_ABORT);
    assert_eq!(t.read_data_cmd(), 7);
    n.sync(20 * SCL, 0xf0, &mut m, &mut t);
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
        n.sync(30 * SCL, pins, &mut m, &mut t);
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

// RP2040 §§4.3.6.2–4, 4.3.17 and RP2350 §§12.2.6.2–4, 12.2.17.
fn pair(con: u32, tar: u32, sar: u32) -> (Network, I2c, I2c) {
    let mut n = Network::default();
    n.wire([4, 5, 6, 7]).unwrap();
    let mut a = I2c::new();
    a.write(IC_CON, con);
    a.write(IC_TAR, tar);
    a.write(IC_ENABLE, 1);
    let mut b = target();
    b.write(IC_ENABLE, 0);
    b.write(
        IC_CON,
        CON_STOP_DET_IFADDRESSED | if sar > 127 { 8 } else { 0 },
    );
    b.write(IC_SAR, sar);
    b.write(IC_ENABLE, 1);
    (n, a, b)
}
#[test]
fn ten_bit_scan_and_combined_read() {
    for addr in 0..1024 {
        let (mut n, mut a, mut b) = pair(CON_RESET | 16, addr, 0x255);
        a.write(IC_DATA_CMD, 7);
        a.write(IC_DATA_CMD, CMD_READ | CMD_STOP);
        n.sync(0, 240, &mut a, &mut b);
        a.write(IC_TAR, 0x155);
        assert_eq!(a.read(IC_TAR), addr);
        n.sync(38 * SCL, 240, &mut a, &mut b);
        if addr == 0x255 {
            assert_eq!(b.read_data_cmd(), 7);
            assert_eq!(b.read_clear(IC_CLR_RD_REQ), 1);
            b.write(IC_DATA_CMD, 42);
            n.sync(38 * SCL, 240, &mut a, &mut b);
            n.sync(48 * SCL + SETUP, 240, &mut a, &mut b);
            assert_eq!(a.read_data_cmd(), 42);
            assert_eq!(a.read_clear(IC_CLR_STOP_DET), 1);
        } else {
            assert_eq!(
                a.tx_abrt_source & 0xffff,
                if addr >> 8 == 2 { 4 } else { 2 }
            );
        }
    }
}
#[test]
fn special_addresses_and_restart_errors() {
    for (con, tar, cmd, ack, source) in [
        (0x65, 0x800, 3, 1, 0),
        (0x65, 0x800, 3, 0, 16),
        (0x65, 0x800, 256, 1, 32),
        (0x65, 0xc55, 3, 1, 0),
        (0x45, 0xc55, 3, 1, 512),
        (0x55, 0x255, 256, 1, 1024),
    ] {
        let (mut n, mut a, mut b) = pair(con, tar, 85);
        assert_eq!(b.read(0x98), 1);
        b.write(0x98, ack);
        a.write(IC_DATA_CMD, cmd | CMD_STOP);
        n.sync(0, 240, &mut a, &mut b);
        n.sync(100 * SCL, 240, &mut a, &mut b);
        assert_eq!(a.tx_abrt_source, source);
        if source == 0 {
            assert_eq!(b.read_data_cmd(), 3);
            assert_eq!(b.read_clear(IC_CLR_GEN_CALL), u32::from(tar == 0x800));
            assert_eq!(b.read_clear(IC_CLR_STOP_DET), u32::from(tar != 0x800));
        }
    }
}
// RP2040 §4.3.8 and RP2350 §12.2.8. A shared prefix must reach the target only once.
#[test]
fn arbitration_continues_through_data() {
    use mimop::components::i2c_target::I2cComponent;
    for host in [false, true] {
        let (mut n, mut a, _) = pair(CON_RESET, 85, 85);
        let mut b = I2c::new();
        n.port(0).attach(I2cComponent::register_file(85));
        a.write(IC_DATA_CMD, 4);
        a.write(IC_DATA_CMD, CMD_STOP | 0x80);
        if host {
            n.input(0, 100 * SCL as u32, request(vec![4, 127], 0))
                .unwrap();
        } else {
            b.write(IC_ENABLE, 1);
            b.write(IC_DATA_CMD, 4);
            b.write(IC_DATA_CMD, CMD_STOP | 127);
        }
        n.sync(0, 240, &mut a, &mut b);
        n.sync(19 * SCL, 240, &mut a, &mut b);
        assert_eq!(a.tx_abrt_source, 0);
        n.sync(28 * SCL, 240, &mut a, &mut b);
        assert_eq!(a.tx_abrt_source & 0xffff, 4096);
        n.sync(29 * SCL, 240, &mut a, &mut b);
        if host {
            assert_eq!(n.result().unwrap().acks, [true; 3]);
        } else {
            assert_eq!(b.tx_abrt_source, 0);
        }
        let I2cComponent::RegisterFile { regs, .. } = &n.port(0).components()[0] else {
            panic!()
        };
        assert_eq!(regs[4], 127);
    }
}

#[test]
fn restored_read_hold_and_unplug() {
    use mimop::state::RestoreState;
    let mut n = Network::default();
    n.wire([4, 5, 6, 7]).unwrap();
    let (mut m, mut t) = (I2c::new(), target());
    m.write(IC_ENABLE, ENABLE_EN);
    m.write(IC_DATA_CMD, CMD_READ | CMD_STOP);
    n.sync(0, 0xf0, &mut m, &mut t);
    n.sync(10 * SCL, 0xf0, &mut m, &mut t);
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
        n.sync(500 + 10 * SCL + SETUP, mask, &mut m, &mut t);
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
    n.sync(SCL, 0, &mut m, &mut t);
    assert_eq!(m.read_clear(IC_CLR_STOP_DET), 1);
    assert_eq!(m.tx_abrt_source, ABRT_USER_ABRT | (1 << TX_FLUSH_SHIFT));
}

// RP2040 §§4.3.6.4, 4.3.17 and RP2350 §§12.2.6.4, 12.2.17.
#[test]
fn unexpected_start_ack_and_sticky_source() {
    use mimop::components::i2c_target::I2cComponent;
    for (con, source) in [(0x65, 128), (0x45, 512)] {
        let (mut n, mut a, mut b) = pair(con, 0xc55, 85);
        n.port(0).attach(I2cComponent::register_file(0));
        a.write(IC_DATA_CMD, CMD_STOP | 77);
        n.sync(0, 240, &mut a, &mut b);
        n.sync(50 * SCL, 240, &mut a, &mut b);
        assert_eq!(a.tx_abrt_source, source);
        a.read_clear(IC_CLR_TX_ABRT);
        assert_eq!(a.tx_abrt_source, source & 512);
        assert_eq!(b.rx_level(), 0);
    }
}

// RP2040 §4.3.17 and RP2350 §12.2.17, IC_TX_ABRT_SOURCE[15:12].
#[test]
fn competing_target_transmitters() {
    let mut n = Network::default();
    n.wire([4, 5, 6, 7]).unwrap();
    let (mut a, mut b) = (target(), target());
    n.input(0, 100, request(vec![], 1)).unwrap();
    n.sync(10, 240, &mut a, &mut b);
    a.write(IC_DATA_CMD, CMD_READ);
    assert_eq!(a.tx_abrt_source, 1 << 15);
    a.read_clear(IC_CLR_TX_ABRT);
    for t in [&mut a, &mut b] {
        assert_eq!(t.read_clear(IC_CLR_RD_REQ), 1);
    }
    a.write(IC_DATA_CMD, 0x80);
    b.write(IC_DATA_CMD, 0x7f);
    n.sync(10, 240, &mut a, &mut b);
    n.sync(20 + SETUP, 240, &mut a, &mut b);
    assert_eq!(n.result().unwrap().bytes, [127]);
    assert_eq!(a.tx_abrt_source, 0x5000);
    assert_eq!(b.tx_abrt_source, 0);
}

#[test]
fn general_call_broadcast_and_initial_ten_bit_read() {
    let (mut n, mut a, mut b) = pair(0x75, 0x255, 0x255);
    a.write(IC_DATA_CMD, CMD_READ | CMD_STOP);
    n.sync(0, 240, &mut a, &mut b);
    n.sync(29 * SCL, 240, &mut a, &mut b);
    assert_eq!(b.read_clear(IC_CLR_RD_REQ), 1);
    assert_eq!(b.rx_level(), 0);
    b.write(IC_DATA_CMD, 42);
    n.sync(29 * SCL, 240, &mut a, &mut b);
    n.sync(39 * SCL + SETUP, 240, &mut a, &mut b);
    assert_eq!(a.read_data_cmd(), 42);
    a = target();
    n.input(
        2_000,
        100,
        I2cTransfer {
            address: 0,
            ..request(vec![1], 0)
        },
    )
    .unwrap();
    n.sync(2_020, 240, &mut a, &mut b);
    for t in [&mut a, &mut b] {
        assert_eq!(t.read_clear(IC_CLR_GEN_CALL), 1);
        assert_eq!(t.read_data_cmd(), 1);
    }
}

// RP2040 §4.3.8 and RP2350 §12.2.8. The host can join either end of the wire.
#[test]
fn host_loses_address_on_peer_port() {
    let (mut n, mut a, mut b) = pair(CON_RESET, 0x54, 0x54);
    a.write(IC_DATA_CMD, CMD_STOP | 77);
    n.sync(0, 240, &mut a, &mut b);
    n.input(
        0,
        100 * SCL as u32,
        I2cTransfer {
            bus: 1,
            ..request(vec![1], 0)
        },
    )
    .unwrap();
    n.sync(10 * SCL, 240, &mut a, &mut b);
    assert!(n.result().unwrap().acks.is_empty());
    n.sync(20 * SCL, 240, &mut a, &mut b);
    assert_eq!(b.read_data_cmd(), 77);
    assert_eq!(a.tx_abrt_source, 0);
}

#[test]
fn custom_target_delays_data_once() {
    use mimop::components::{
        external::Component,
        i2c_target::{I2cComponent, I2cTarget},
    };
    #[derive(Debug, Clone)]
    struct Slow;
    impl Component for Slow {
        fn id(&self) -> &str {
            "slow"
        }
        fn pins(&self) -> Vec<(mimop::bus_component::BusSignal, String)> {
            vec![]
        }
    }
    impl I2cTarget for Slow {
        fn address(&self) -> u8 {
            85
        }
        fn start(&mut self) {}
        fn stop(&mut self) {}
        fn write(&mut self, _: u8) -> bool {
            true
        }
        fn read(&mut self) -> u8 {
            42
        }
        fn stretch_cycles(&mut self) -> u32 {
            100
        }
    }
    let mut n = Network::default();
    n.port(0).attach(I2cComponent::Custom(Box::new(Slow)));
    let (mut a, mut b) = (I2c::new(), I2c::new());
    n.input(0, 100, request(vec![], 1)).unwrap();
    n.sync(10, 0, &mut a, &mut b);
    n.sync(19, 0, &mut a, &mut b);
    assert_eq!(n.due(), 119);
    n.sync(120, 0, &mut a, &mut b);
    assert_eq!(n.result().unwrap().bytes, [42]);
}

// RP2040 §§4.3.8–9 and RP2350 §§12.2.8–9.
#[test]
fn synchronized_clock_then_winners_clock() {
    let (mut n, mut a, _) = pair(CON_RESET, 87, 85);
    let mut b = I2c::new();
    n.port(1)
        .attach(mimop::components::i2c_target::I2cComponent::register_file(
            85,
        ));
    b.write(IC_FS_SPKLEN, 3);
    b.write(IC_FS_SCL_LCNT, 10);
    b.write(IC_ENABLE, 1);
    for c in [&mut a, &mut b] {
        c.write(IC_DATA_CMD, CMD_STOP | 42);
    }
    n.sync(0, 240, &mut a, &mut b);
    assert_eq!(n.due(), 16 + 14);
    n.sync(300, 240, &mut a, &mut b);
    assert_eq!(a.tx_abrt_source, ARB_LOST);
    assert_eq!(n.due(), 300 + 9 * (16 + 11));
    n.sync(300 + 10 * (16 + 11), 240, &mut a, &mut b);
    assert_eq!(b.read_clear(IC_CLR_STOP_DET), 1);
}

#[test]
fn late_master_waits_for_stop() {
    let (mut n, mut a, mut b) = pair(CON_RESET, 85, 85);
    n.input(0, 100, request(vec![1], 0)).unwrap();
    a.write(IC_DATA_CMD, CMD_STOP | 2);
    n.sync(5, 240, &mut a, &mut b);
    n.sync(20, 240, &mut a, &mut b);
    assert_eq!(n.due(), 20 + SCL);
    n.sync(21 * SCL, 240, &mut a, &mut b);
    assert_eq!(b.read_data_cmd(), 1);
    assert_eq!(b.read_data_cmd(), 2);
}

// RP2040 §§4.3.8, 4.3.17 and RP2350 §§12.2.8, 12.2.17.
// STOP_DET_IF_MASTER_ACTIVE is tied low even after losing the reader ACK.
#[test]
fn reader_nack_loses_to_ack_then_observes_stop() {
    let mut n = Network::default();
    n.port(0)
        .attach(mimop::components::i2c_target::I2cComponent::register_file(
            85,
        ));
    let (mut a, mut b) = (I2c::new(), I2c::new());
    a.write(IC_CON, CON_RESET | (1 << 10));
    assert_eq!(a.read(IC_CON), CON_RESET);
    a.write(IC_ENABLE, 1);
    a.write(IC_DATA_CMD, CMD_READ | CMD_STOP);
    n.input(0, 100 * SCL as u32, request(vec![], 2)).unwrap();
    n.sync(0, 0, &mut a, &mut b);
    n.sync(19 * SCL, 0, &mut a, &mut b);
    assert_eq!(a.tx_abrt_source, ARB_LOST);
    assert_eq!(a.read_clear(IC_CLR_STOP_DET), 0);
    n.sync(29 * SCL, 0, &mut a, &mut b);
    assert_eq!(a.read_clear(IC_CLR_STOP_DET), 1);
    assert_eq!(n.result().unwrap().bytes.len(), 2);
}

#[test]
fn missed_start_cannot_ack_after_wake() {
    let mut n = Network::default();
    let (mut t, mut b) = (target(), I2c::new());
    n.input(0, 100, request(vec![1], 0)).unwrap();
    n.sync_clocked(1, 0, &mut t, &mut b, [true, false]);
    n.sync(20, 0, &mut t, &mut b);
    assert_eq!(n.result().unwrap().acks, [false]);
}

#[test]
fn gated_stretch_has_host_timeout() {
    let mut n = Network::default();
    let (mut t, mut b) = (target(), I2c::new());
    n.input(0, 100, request(vec![], 1)).unwrap();
    n.sync(10, 0, &mut t, &mut b);
    assert_ne!(t.raw_latched & INT_RD_REQ, 0);
    n.defer_controllers([true, false], 10_000_000);
    n.sync_clocked(10_000_010, 0, &mut t, &mut b, [true, false]);
    let result = n.result().unwrap();
    assert_eq!(result.acks, [true]);
    assert!(result.bytes.is_empty());
}

#[test]
fn gated_co_master_cannot_win_a_pending_address() {
    let (mut n, mut a, mut b) = pair(CON_RESET, 84, 85);
    a.write(IC_DATA_CMD, CMD_STOP | 2);
    n.input(0, 100, request(vec![1], 0)).unwrap();
    n.sync(0, 240, &mut a, &mut b);
    n.sync(1, 240, &mut a, &mut b);
    n.sync_clocked(20, 240, &mut a, &mut b, [true, false]);
    assert_eq!(n.result().unwrap().acks, [true, true]);
    assert_eq!(b.read_data_cmd(), 1);
}

#[test]
fn host_times_out_when_co_master_waits_for_a_command() {
    let (mut n, mut a, mut b) = pair(CON_RESET, 85, 85);
    a.write(IC_DATA_CMD, 1);
    n.input(0, 100, request(vec![1, 2], 0)).unwrap();
    n.sync(0, 240, &mut a, &mut b);
    n.sync(19, 240, &mut a, &mut b);
    assert_eq!(n.running_due([true, false]), 19 + network::HOST_TIMEOUT);
    n.sync_clocked(n.due(), 240, &mut a, &mut b, [true, false]);
    assert_eq!(n.result().unwrap().acks, [true, true]);
}

#[test]
fn gated_listener_cannot_extend_a_peers_stretch() {
    let mut n = Network::default();
    n.wire([4, 5, 6, 7]).unwrap();
    let (mut a, mut b) = (target(), target());
    for _ in 0..FIFO_DEPTH {
        b.inject_rx(0);
    }
    n.input(0, 100, request(vec![1], 0)).unwrap();
    n.sync(10, 240, &mut a, &mut b);
    assert_eq!(n.due(), 10 + network::HOST_TIMEOUT);
    b.read_data_cmd();
    n.sync_clocked(11, 240, &mut a, &mut b, [true, false]);
    n.sync_clocked(21, 240, &mut a, &mut b, [true, false]);
    assert_eq!(n.result().unwrap().acks, [true, true]);
    assert_eq!(a.rx_level(), 0);
    assert_eq!(b.rx_level(), FIFO_DEPTH);
}

// RP2040 §4.3.17 and RP2350 §12.2.17, IC_RAW_INTR_STAT.TX_EMPTY.
#[test]
fn tx_empty_ctrl_waits_for_the_shift_register() {
    for (ctrl, empty_while_shifting) in [(0, INT_TX_EMPTY), (CON_TX_EMPTY_CTRL, 0)] {
        let (mut n, mut a, mut b) = pair(CON_RESET | ctrl, 85, 85);
        a.write(IC_DATA_CMD, 1);
        n.sync(0, 240, &mut a, &mut b);
        let empty = |a: &I2c| a.raw_intr_stat() & INT_TX_EMPTY;
        n.sync(10 * SCL - 1, 240, &mut a, &mut b);
        assert_eq!((a.tx_level(), empty(&a)), (1, 0));
        n.sync(10 * SCL, 240, &mut a, &mut b);
        assert_eq!((a.tx_level(), empty(&a)), (0, empty_while_shifting));
        n.sync(19 * SCL, 240, &mut a, &mut b);
        assert_eq!((a.tx_level(), empty(&a)), (0, INT_TX_EMPTY));
        assert_eq!(b.read_data_cmd(), 1);
    }
}
