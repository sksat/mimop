use mimop::{
    board::{Board, BoardInput},
    board_io::{I2cTransfer, SpiTransfer},
    time::Tick,
};
use mimop_nrf52840_dk::Nrf52840Dk;
use mimop_xiao_nrf52840::XiaoNrf52840;

fn run(mut b: impl Board + BoardInput, name: &str) {
    let elf = if name.ends_with("demo") {
        let Some(elf) =
            mimop_testkit::firmware::build_nrf(env!("CARGO_MANIFEST_DIR"), "firmware-hal", name)
        else {
            return;
        };
        elf
    } else {
        let path = std::env::var("NRF_SERIAL_ELFS").unwrap();
        std::fs::read(format!("{path}/{name}")).unwrap()
    };
    b.load_elf(&elf).unwrap();
    b.run_until(Tick(300000));
    assert!(!b.is_halted(), "{}", b.debug_summary());
    let embassy = !name.ends_with("demo");
    for i in 1..=2 {
        if name.starts_with("spi") {
            b.spi_transfer(SpiTransfer {
                bus: if embassy { 2 } else { 0 },
                words: vec![42; 8],
                hz: 1000000,
            })
            .unwrap();
            b.run_until(Tick(300000 + i * 200000));
            let result = b.take_spi_result().unwrap();
            assert_eq!(
                result.words,
                if embassy {
                    (1..=8).map(Some).collect()
                } else {
                    vec![Some(if i == 1 { 0 } else { 42 }); 8]
                },
                "{}",
                b.debug_summary()
            );
        } else {
            b.i2c_transfer(I2cTransfer {
                bus: 0,
                address: if embassy { 0x55 } else { 0x1a },
                write: if i == 1 { vec![42; 8] } else { vec![] },
                read: if i == 1 { 0 } else { 8 },
                restart: false,
                hz: 100000,
            })
            .unwrap();
            b.run_until(Tick(300000 + i * 200000));
            let result = b
                .take_i2c_result()
                .unwrap_or_else(|| panic!("{}", b.debug_summary()));
            assert!(result.acks.iter().all(|&v| v), "{}", b.debug_summary());
            if i == 2 {
                assert_eq!(
                    result.bytes,
                    if embassy {
                        (1..=8).collect()
                    } else {
                        vec![42; 8]
                    }
                )
            }
        }
        assert!(!b.is_halted(), "{}", b.debug_summary());
    }
}
#[test]
#[ignore = "set NRF_SERIAL_ELFS to the directory containing Embassy nrf52840 spis and twis binaries"]
fn embassy_spis() {
    run(XiaoNrf52840::default(), "spis")
}
#[test]
#[ignore = "set NRF_SERIAL_ELFS to the directory containing Embassy nrf52840 spis and twis binaries"]
fn embassy_twis() {
    run(XiaoNrf52840::default(), "twis")
}
#[test]
fn hal_spis() {
    run(Nrf52840Dk::default(), "spis-demo")
}
#[test]
fn hal_twis() {
    run(Nrf52840Dk::default(), "twis-dma-demo")
}
