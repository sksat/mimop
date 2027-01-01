use mimop::{board_io::BoardSignals, bus::BusAccessor, time::Tick};
use mimop_nucleo_g071rb::NucleoG071rb as Dut;
use mimop_stm32g071::gpio::PortId;
const U: u32 = 0x40004400;
const V2: bool = true;
const PORT: PortId = PortId::A;
const TX: usize = 2;
const TX_MASK: u64 = 1 << 2;
const DE: usize = 1;
const SETUP: &[(u32, u32)] = &[
    (0x40021034, 1),
    (0x4002103c, 1 << 17),
    (0x50000000, 0xa8),
    (0x50000020, 0x1110),
];
fn advance(board: &mut Dut, t: u64) {
    board.soc_mut().bus_mut().set_tick(Tick(t));
}
include!("../../tests/serial_peer.rs");
