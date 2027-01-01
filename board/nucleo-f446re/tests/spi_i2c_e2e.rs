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
