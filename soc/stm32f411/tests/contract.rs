use essiun_core::bus::{AccessWidth, BusAccessKind, BusAccessor, BusError};
use essiun_core::time::Tick;
use essiun_stm32f411::{
    bus::Stm32f411Bus,
    gpio::{GpioPort, PortId},
    memory_map as map,
    rcc::Rcc,
    usart::Usart,
};

#[test]
fn rcc_switch_and_prescalers() {
    let mut r = Rcc::new(None);
    assert_eq!(r.read(0), 0x83);
    r.write(8, 0x0000_9002, !0);
    assert_eq!(r.clocks().sysclk_hz, 16_000_000);
    assert_eq!(r.clocks().apb1_div, 2);
    r.write(0, 0x0001_0083, !0);
    assert_eq!(r.read(0) & (1 << 17), 0);
}

#[test]
fn gpio_pad_and_bsrr() {
    let mut g = GpioPort::new(PortId::A);
    g.write(0, 1 << 10, !0);
    g.write(0x18, 1 << 5 | 1 << 21, !0);
    assert_eq!(g.read(0x14) & (1 << 5), 1 << 5);
    assert_eq!(g.pad_levels() & (1 << 5), 1 << 5);
}

#[test]
fn uart_wire_is_partition_invariant() {
    fn run(partition: &[u64]) -> Vec<(u16, Tick)> {
        let mut u = Usart::new();
        u.write(8, 0x8b, !0, Tick(0));
        u.write(0xc, (1 << 13) | (1 << 3), !0, Tick(0));
        u.write(4, b'H' as u32, !0, Tick(0));
        for &t in partition {
            u.sync(Tick(t));
        }
        u.take_tx().into_iter().map(|f| (f.data, f.end)).collect()
    }
    assert_eq!(run(&[10, 1000, 2780]), run(&[2780]));
    assert_eq!(run(&[2780]), vec![(b'H' as u16, Tick(2780))]);
}

#[test]
fn bus_alias_gates_probe_and_flash_error() {
    let mut b = Stm32f411Bus::new(None);
    b.load_flash(0, &[1, 2, 3, 4]);
    assert_eq!(b.read32(&(), 0).unwrap(), 0x0403_0201);
    assert_eq!(b.read32(&(), map::FLASH_BASE).unwrap(), 0x0403_0201);
    assert_eq!(b.read32(&(), map::GPIOA_BASE).unwrap(), 0);
    assert_eq!(
        b.probe(&(), 0xdead_beef, AccessWidth::Word, BusAccessKind::Read),
        b.read32(&(), 0xdead_beef).map(|_| ())
    );
    assert_eq!(
        b.read32(&(), 1),
        Err(BusError::Alignment {
            address: 1,
            width: AccessWidth::Word
        })
    );
    b.write32(&(), map::FLASH_BASE, 0).unwrap();
    assert_ne!(
        b.read32(&(), map::FLASH_INTERFACE_BASE + 0xc).unwrap() & (1 << 7),
        0
    );
}
