use essiun_core::{bus::BusAccessor, time::Tick};
use essiun_stm32f411::{
    bus::Stm32f411Bus,
    gpio::{PinDrive, PortId},
    memory_map as m,
    usart::UsartId,
};

#[test]
fn hsi_blink_and_hello_on_usart2() {
    let mut b = Stm32f411Bus::new(Some(8_000_000));
    b.write32(&(), m::RCC_BASE + 0x30, 1).unwrap();
    b.write32(&(), m::RCC_BASE + 0x40, 1 << 17).unwrap();
    let moder = b.read32(&(), m::GPIOA_BASE).unwrap();
    b.write32(
        &(),
        m::GPIOA_BASE,
        (moder & !(3 << 10 | 3 << 4 | 3 << 6)) | (1 << 10) | (2 << 4) | (2 << 6),
    )
    .unwrap();
    b.write32(&(), m::GPIOA_BASE + 0x20, 0x7700).unwrap();
    b.write32(&(), m::USART2_BASE + 8, 0x8b).unwrap();
    b.write32(&(), m::USART2_BASE + 12, 0x200c).unwrap();
    assert_eq!(b.gpio(PortId::A).drive()[2], PinDrive::Undriven);
    b.gpio_mut(PortId::A).set_af_output(2, Some(true));
    assert_eq!(b.gpio(PortId::A).drive()[2], PinDrive::High);
    b.write32(&(), m::GPIOA_BASE + 0x18, 1 << 5).unwrap();
    assert_eq!(b.gpio(PortId::A).drive()[5], PinDrive::High);
    for (i, &byte) in b"Hi\r\n".iter().enumerate() {
        let at = Tick(1390 * (i as u64 + 1));
        b.set_now(at);
        assert_ne!(b.read32(&(), m::USART2_BASE).unwrap() & 0x80, 0);
        b.write32(&(), m::USART2_BASE + 4, byte as u32).unwrap();
    }
    b.set_now(Tick(6950));
    let frames = b.usart_mut(UsartId::Two).take_tx();
    assert_eq!(
        frames.iter().map(|f| f.data as u8).collect::<Vec<_>>(),
        b"Hi\r\n"
    );
    assert_eq!(
        frames.iter().map(|f| f.end).collect::<Vec<_>>(),
        [Tick(2780), Tick(4170), Tick(5560), Tick(6950)]
    );
    b.write32(&(), m::GPIOA_BASE + 0x18, 1 << 21).unwrap();
    assert_eq!(b.gpio(PortId::A).drive()[5], PinDrive::Low);
}
