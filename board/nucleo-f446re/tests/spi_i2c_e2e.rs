use mimop_nucleo_f446re::NucleoF446re as Board;
use mimop_stm32f4::{
    gpio::PortId,
    i2c::{I2cComponent, I2cId},
    spi::{SpiComponent, SpiId},
};
include!("../../nucleo-f411re/tests/support/spi_i2c.rs");

// RM0390 §26.6.2, Fig. 317. CK and WS connect two independent, opposite SD routes.
#[test]
fn paired_audio_component() {
    let mut b = Board::new();
    let secondary = "audio,source=1,ck=PB13,ws=PB12,sdin=PB15,i2s=2";
    let peer = secondary.parse().unwrap();
    assert!(b.attach_bus_component(&peer).is_err());
    b.attach_bus_component(&"audio,ck=PA5,ws=PA4,sdout=PA7,i2s=1".parse().unwrap())
        .unwrap();
    for wrong in [
        secondary.replace("sdin", "sdout"),
        secondary.replace("source=1", "source=2"),
    ] {
        assert!(b.attach_bus_component(&wrong.parse().unwrap()).is_err());
    }
    b.attach_bus_component(&peer).unwrap();
    assert_eq!(peer.to_string().parse(), Ok(peer));
    let bus = b.soc_mut().bus_mut();
    for (addr, v) in [
        (0x40023830, 3),
        (0x40023840, 1 << 14),
        (0x40023844, 4096),
        (0x40020000, 0xaa00),
        (0x40020020, 0x55550000),
        (0x40020400, 0xaa000000),
        (0x40020424, 0x50550000),
        (0x40023884, 8 | (100 << 6) | (2 << 24) | (2 << 28)),
        (0x40023800, 0x04000083),
        (0x4000381c, 0xd00),
        (0x40013020, 32),
        (0x4001301c, 0xe00),
        (0x4001300c, 0x1234),
    ] {
        bus.write32(&(), addr, v).unwrap();
    }
    bus.audio_port(SpiId::Two)
        .unwrap()
        .enqueue(mimop::components::audio::AudioSample {
            tick: Tick(0),
            channel: 0,
            value: 0x4567,
        })
        .unwrap();
    for _ in 0..11 {
        bus.set_now(bus.next_event().unwrap());
    }
    let mut copy = Board::new();
    copy.restore_state(&b.save_state().unwrap()).unwrap();
    for c in [&mut b, &mut copy] {
        assert!(c.bus_components().iter().all(|p| p.routed));
        let bus = c.soc_mut().bus_mut();
        for _ in 11..32 {
            bus.set_now(bus.next_event().unwrap());
        }
        assert_eq!(bus.read32(&(), 0x4000380c).unwrap(), 0x4567);
        assert_eq!(
            bus.audio_port(SpiId::One).unwrap().take().unwrap().value,
            0x1234
        );
    }
    assert!(b.save_state().unwrap() == copy.save_state().unwrap());
}

// RM0390 §26.6.2. A slave pair accepts the same external clock only with both AF routes present.
#[test]
fn slave_audio_pair_clock() {
    let mut board = Board::new();
    for spec in [
        "audio,ck=PA5,ws=PA4,sdout=PA7,i2s=1",
        "audio,source=1,ck=PB13,ws=PB12,sdin=PB15,i2s=2",
    ] {
        board.attach_bus_component(&spec.parse().unwrap()).unwrap();
    }
    let bus = board.soc_mut().bus_mut();
    for (addr, v) in [
        (0x40023830, 3),
        (0x40023840, 1 << 14),
        (0x40023844, 4096),
        (0x40020000, 0xaa00),
        (0x40020020, 0x55550000),
        (0x40020400, 0xaa000000),
        (0x40020424, 0x50550000),
        (0x4000381c, 0xd00),
        (0x4001301c, 0xc00),
    ] {
        bus.write32(&(), addr, v).unwrap();
    }
    for connected in [true, false] {
        bus.write32(
            &(),
            0x40020424,
            if connected { 0x50550000 } else { 0x50050000 },
        )
        .unwrap();
        for channel in [false, true] {
            bus.write32(&(), 0x4001300c, 0x7171).unwrap();
            for bit in (0..16).rev() {
                bus.gpio_mut(PortId::B)
                    .set_external(15, Some(0x3421 & (1 << bit) != 0));
                for ck in [true, false] {
                    bus.i2s_input(SpiId::One, ck, channel ^ (bit == 0), false);
                }
            }
            assert_eq!(
                bus.read32(&(), 0x40003808).unwrap() & 1,
                u32::from(connected)
            );
            if connected {
                assert_eq!(bus.read32(&(), 0x4000380c).unwrap(), 0x3421);
            }
        }
    }
}

// RM0390 §28. SCK, FS and SD must name the same SAI block.
#[test]
fn sai_endpoint() {
    use mimop::board::BoardSignals as _;
    let mut board = Board::new();
    let name = "audio,ck=PB10,ws=PA3,sdout=PB2,sai=1A";
    let spec = name.parse().unwrap();
    let wrong = name.replace("1A", "2B");
    assert!(board.attach_bus_component(&wrong.parse().unwrap()).is_err());
    board.attach_bus_component(&spec).unwrap();
    assert!(board.attach_bus_component(&spec).is_err());
    let mut restored = Board::new();
    restored
        .restore_state(&board.save_state().unwrap())
        .unwrap();
    assert_eq!(restored.bus_components()[0].instance, "SAI1A");
    assert_eq!(restored.bus_components()[0].spec.to_string(), name);
}
