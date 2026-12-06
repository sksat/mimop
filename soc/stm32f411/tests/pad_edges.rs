use essiun_core::{bus::BusAccessor, time::Tick};
use essiun_stm32f411::{
    bus::Stm32f411Bus,
    gpio::{PortId, reg},
    memory_map as m,
};

#[test]
fn records_only_pad_level_changes() {
    let mut bus = Stm32f411Bus::new(None);
    bus.set_pad_edge_recording(true);
    bus.write32(&(), m::RCC_BASE + 0x30, 1).unwrap();
    bus.write32(&(), m::GPIOA_BASE + reg::ODR, 1 << 5).unwrap();
    assert!(bus.take_pad_edges().is_empty());
    bus.set_now(Tick(7));
    bus.write32(&(), m::GPIOA_BASE + reg::MODER, 1 << 10)
        .unwrap();
    bus.write32(&(), m::GPIOA_BASE + reg::BSRR, 1 << 5).unwrap();
    bus.set_now(Tick(8));
    bus.write32(&(), m::GPIOA_BASE + reg::BSRR, 1 << 21)
        .unwrap();
    bus.set_now(Tick(9));
    bus.write32(&(), m::GPIOA_BASE + reg::ODR, 1 << 5).unwrap();
    let edges = bus.take_pad_edges();
    assert_eq!(
        edges
            .iter()
            .map(|e| (e.tick, e.port, e.pin, e.level))
            .collect::<Vec<_>>(),
        vec![
            (Tick(7), PortId::A, 5, true),
            (Tick(8), PortId::A, 5, false),
            (Tick(9), PortId::A, 5, true)
        ]
    );
    assert!(bus.take_pad_edges().is_empty());
}

#[test]
fn cpu_stores_have_identical_edge_ticks_in_both_loops() {
    use essiun_stm32f411::system::Stm32f411System;
    let machine = || {
        let mut s = Stm32f411System::new(None);
        let mut image = [0xff; 16];
        image[..4].copy_from_slice(&0x2002_0000u32.to_le_bytes());
        image[4..8].copy_from_slice(&0x0800_0009u32.to_le_bytes());
        image[8..10].copy_from_slice(&0x6001u16.to_le_bytes()); // str r1, [r0]
        image[10..12].copy_from_slice(&0x6002u16.to_le_bytes()); // str r2, [r0]
        image[12..14].copy_from_slice(&0xe7feu16.to_le_bytes());
        s.bus_mut().load_flash(0, &image);
        s.reset().unwrap();
        s.cpu_write32(m::RCC_BASE + 0x30, 1).unwrap();
        s.cpu_write32(m::GPIOA_BASE + reg::MODER, 1 << 10).unwrap();
        s.cpu_mut().r[0] = m::GPIOA_BASE + reg::BSRR;
        s.cpu_mut().r[1] = 1 << 5;
        s.cpu_mut().r[2] = 1 << 21;
        s.bus_mut().set_pad_edge_recording(true);
        s
    };
    let mut a = machine();
    let mut b = machine();
    a.step_one();
    a.step_one();
    b.run_until(Tick(2));
    assert_eq!(a.bus_mut().take_pad_edges(), b.bus_mut().take_pad_edges());
}

#[test]
fn recording_and_undrained_edges_survive_system_reset() {
    use essiun_stm32f411::system::Stm32f411System;
    let mut s = Stm32f411System::new(None);
    let mut image = [0xff; 16];
    image[..4].copy_from_slice(&0x2002_0000u32.to_le_bytes());
    image[4..8].copy_from_slice(&0x0800_0009u32.to_le_bytes());
    image[8..10].copy_from_slice(&0xe7feu16.to_le_bytes());
    s.bus_mut().load_flash(0, &image);
    s.reset().unwrap();
    s.bus_mut().set_pad_edge_recording(true);
    s.cpu_write32(m::RCC_BASE + 0x30, 1).unwrap();
    s.cpu_write32(m::GPIOA_BASE + reg::ODR, 1 << 5).unwrap();
    s.cpu_write32(m::GPIOA_BASE + reg::MODER, 1 << 10).unwrap();
    s.reset().unwrap();
    assert_eq!(s.bus_mut().take_pad_edges().len(), 1);
    s.cpu_write32(m::RCC_BASE + 0x30, 1).unwrap();
    s.cpu_write32(m::GPIOA_BASE + reg::MODER, 1 << 10).unwrap();
    s.cpu_write32(m::GPIOA_BASE + reg::BSRR, 1 << 5).unwrap();
    assert_eq!(s.bus_mut().take_pad_edges().len(), 1);
}

#[test]
fn input_pull_change_is_not_an_output_edge() {
    let mut bus = Stm32f411Bus::new(None);
    bus.set_pad_edge_recording(true);
    bus.write32(&(), m::RCC_BASE + 0x30, 1).unwrap();
    bus.write32(&(), m::GPIOA_BASE + reg::PUPDR, 1 << 8)
        .unwrap();
    assert!(bus.take_pad_edges().is_empty());
}
