//! Board profile for the Seeed Studio XIAO nRF52840 board.

use mimop::board::LedStates;
use mimop_nrf52840::{Board, Wiring};
pub struct XiaoNrf52840Wiring;
pub type XiaoNrf52840 = Board<XiaoNrf52840Wiring>;
pub const DIGITAL: [u8; 11] = [2, 3, 28, 29, 4, 5, 43, 44, 45, 46, 47];
impl Wiring for XiaoNrf52840Wiring {
    const USB: bool = true;
    const QSPI: Option<[u8; 3]> = Some([0x85, 0x60, 0x15]);
    const ID: &'static str = "xiao-nrf52840";
    const DIGITAL: &'static [u8] = &DIGITAL;
    const ALIASES: &'static [(&'static str, u8)] = &[("RED", 26), ("GREEN", 30), ("BLUE", 6)];
    fn leds(low: u64) -> LedStates {
        let [red, green, blue] = [26, 30, 6].map(|pin| low & (1 << pin) != 0);
        LedStates::Rgb { red, green, blue }
    }
}
