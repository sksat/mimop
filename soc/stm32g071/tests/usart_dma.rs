use essiun_core::{bus::BusAccessor, time::Tick};
use essiun_stm32g071::{bus::Stm32g071Bus, dma_map, gpio::PortId};

#[test]
fn usart2_dma_tx_reaches_pa2_on_frame_end() {
    let mut b = Stm32g071Bus::new(None);
    b.write32(&(), 0x4002_1034, 1).unwrap();
    b.write32(&(), 0x4002_1038, 1).unwrap();
    b.write32(&(), 0x4002_103c, 1 << 17).unwrap();
    b.write32(&(), 0x5000_0000, 0xebff_ffef).unwrap();
    b.write32(&(), 0x5000_0020, 1 << 8).unwrap();
    b.write32(&(), 0x4000_440c, 16).unwrap();
    b.write32(&(), 0x4000_4408, 1 << 7).unwrap();
    b.write32(&(), 0x4000_4400, 1 | 1 << 3).unwrap();
    b.load_sram(0, b"AB");
    b.write32(&(), 0x4002_0800, dma_map::USART2_TX as u32)
        .unwrap();
    b.write32(&(), 0x4002_0010, 0x4000_4428).unwrap();
    b.write32(&(), 0x4002_0014, 0x2000_0000).unwrap();
    b.write32(&(), 0x4002_000c, 2).unwrap();
    b.write32(&(), 0x4002_0008, 1 | 1 << 4 | 1 << 7).unwrap();
    for tick in 1..500 {
        b.set_tick(Tick(tick));
    }
    let frames = b.take_tx_on_pin(PortId::A, 2);
    assert_eq!(
        frames.iter().map(|f| f.data as u8).collect::<Vec<_>>(),
        b"AB"
    );
    assert_eq!(
        frames.iter().map(|f| f.end.0).collect::<Vec<_>>(),
        vec![320, 480]
    );
}

#[test]
fn unsupported_request_selected_for_enabled_channel_halts() {
    let mut b = Stm32g071Bus::new(None);
    b.write32(&(), 0x4002_1038, 1).unwrap();
    b.write32(&(), 0x4002_0008, 1).unwrap();
    b.write32(&(), 0x4002_0800, 99).unwrap();
    assert!(b.halt_reason().unwrap().contains("DMAMUX request 99"));
}
