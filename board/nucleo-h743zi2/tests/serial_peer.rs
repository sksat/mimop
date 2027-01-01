use mimop::{board_io::BoardSignals, bus::BusAccessor, time::Tick};
use mimop_nucleo_h743zi2::NucleoH743zi2 as Dut;
use mimop_stm32h743::gpio::PortId;
const U: u32 = 0x40004800;
const V2: bool = true;
const PORT: PortId = PortId::D;
const TX: usize = 8;
const TX_MASK: u64 = 1 << 56;
const DE: usize = 60;
const SETUP: &[(u32, u32)] = &[
    (0x580244e0, 8),
    (0x580244e8, 1 << 18),
    (0x58020c24, 0x70077),
    (0x58020c00, 0x20a << 16),
];
fn advance(board: &mut Dut, t: u64) {
    board.soc_mut().bus_mut().sync(Tick(t));
}
include!("../../tests/serial_peer.rs");
