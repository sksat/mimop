use mimop::{board_io::BoardSignals, bus::BusAccessor, time::Tick};
use mimop_blue_pill::BluePill as Dut;
use mimop_stm32f103::gpio::PortId;
const U: u32 = 0x40004400;
const V2: bool = false;
const PORT: PortId = PortId::A;
const TX: usize = 2;
const TX_MASK: u64 = 1 << 2;
const DE: usize = 1;
const SETUP: &[(u32, u32)] = &[
    (0x40021018, 5),
    (0x4002101c, 1 << 17),
    (0x40010800, 0x44444b44),
];
fn advance(board: &mut Dut, t: u64) {
    board.soc_mut().bus_mut().set_now(Tick(t));
}
include!("../../tests/serial_peer.rs");
