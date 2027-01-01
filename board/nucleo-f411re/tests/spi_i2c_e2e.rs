use mimop_nucleo_f411re::NucleoF411re as Board;
use mimop_stm32f4::{
    gpio::PortId,
    i2c::{I2cComponent, I2cId},
    spi::{SpiComponent, SpiId},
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
    assert!(board.bus_components()[0].ever_routed);
    let err = run("'24c02,scl=PA0,sda=PA1'").err().unwrap();
    assert!(
        err.starts_with("component 24c02@0x50,scl=PA0,sda=PA1: "),
        "{err}"
    );
}

// RM0383 §20.4.2. I2S2ext receives on PB14 while I2S2 drives PB15 and both clocks.
#[test]
fn duplex_audio_restore() {
    use mimop::components::audio::AudioSample;
    let mut board = Board::new();
    for invalid in [
        "audio,ck=PB13,ws=PB12,sdout=PB14",
        "audio,ck=PB13,ws=PB12,sdout=PB14,sdin=PC2",
        "audio,ck=PB13,ws=PB12,sdout=PB15,sdin=PC3",
    ] {
        assert!(
            board
                .attach_bus_component(&invalid.parse().unwrap())
                .is_err()
        );
    }
    let spec = "audio,ck=PB13,ws=PB12,sdout=PB15,sdin=PB14,i2s=2";
    board.attach_bus_component(&spec.parse().unwrap()).unwrap();
    let b = board.soc_mut().bus_mut();
    for (addr, v) in [
        (0x40023830, 2),
        (0x40023840, 1 << 14),
        (0x40023820, 1 << 14),
        (0x40023820, 0),
        (0x40020400, 0xaa000000),
        (0x40020424, 0x56550000),
        (0x40023884, 8 | (100 << 6) | (2 << 24) | (2 << 28)),
        (0x40023800, 0x04000083),
        (0x4000341c, 0xd00),
        (0x40003820, 32),
        (0x4000381c, 0xe00),
        (0x4000380c, 0x1357),
    ] {
        b.write32(&(), addr, v).unwrap();
    }
    b.extension_audio_port(SpiId::Two)
        .unwrap()
        .enqueue(AudioSample {
            tick: Tick(0),
            channel: 0,
            value: 0x2345,
        })
        .unwrap();
    for _ in 0..7 {
        b.set_now(b.next_event().unwrap());
    }
    let mut copy = Board::new();
    copy.restore_state(&board.save_state().unwrap()).unwrap();
    for c in [&mut board, &mut copy] {
        assert!(c.bus_components()[0].routed);
        let b = c.soc_mut().bus_mut();
        for _ in 7..32 {
            b.set_now(b.next_event().unwrap());
        }
        assert_eq!(b.read32(&(), 0x4000340c).unwrap(), 0x2345);
        assert_eq!(
            b.audio_port(SpiId::Two).unwrap().take().unwrap().value,
            0x1357
        );
    }
    assert!(board.save_state().unwrap() == copy.save_state().unwrap());
}
