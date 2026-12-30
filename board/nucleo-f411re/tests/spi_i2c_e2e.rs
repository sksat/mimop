use mimop_nucleo_f411re::NucleoF411reSystem as Board;
use mimop_stm32f411::{
    gpio::PortId,
    i2c::{I2cDeviceModel, I2cId},
    spi::{SpiDeviceModel, SpiId},
};
include!("../../nucleo-f411re/tests/support/spi_i2c.rs");

#[test]
fn fixture_devices() {
    use mimop_testkit::firmware_fixture::{FixtureFile, run_board_per_fixture};
    let Some(elf) = mimop_testkit::firmware::build_m4_asm(env!("CARGO_MANIFEST_DIR"), "routed")
    else {
        return;
    };
    let run = |devices: &str| {
        let fixture = FixtureFile::from_toml_str(&format!(
            "firmware='routed'\nboard='nucleo-f411re'\nrun_until_tick=30000\ncomponent=[{devices}]"
        ))
        .unwrap();
        let mut board = Board::new();
        board.load_elf(&elf).unwrap();
        run_board_per_fixture(&mut board, &fixture)?;
        Ok::<_, String>(board)
    };
    let mut board =
        run("'24c02,scl=PB8,sda=PB9','spi-regs,sck=PA5,miso=PA6,mosi=PA7,cs=PB6'").unwrap();
    assert_eq!(
        board.soc_mut().bus_mut().read32(&(), 0x20000000).unwrap(),
        0x2a0b
    );
    assert!(board.bus_devices()[0].ever_routed);
    let err = run("'24c02,scl=PA0,sda=PA1'").err().unwrap();
    assert!(
        err.starts_with("component 24c02@0x50,scl=PA0,sda=PA1: "),
        "{err}"
    );
}
