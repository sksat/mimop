use essiun_core::{bus::BusAccessor, time::Tick};
use essiun_stm32g071::{dma_map, gpio::PortId, system::Stm32g071System};

fn machine() -> Stm32g071System {
    let mut s = Stm32g071System::new(None);
    let mut image = vec![0xff; 0x100];
    image[..4].copy_from_slice(&0x2000_9000u32.to_le_bytes());
    image[4..8].copy_from_slice(&0x0800_0041u32.to_le_bytes());
    image[0x40..0x44].copy_from_slice(&[0x00, 0xbf, 0xfe, 0xe7]);
    s.bus_mut().load_flash(0, &image);
    s.reset().unwrap();
    s
}

#[test]
fn system_reset_keeps_time_sram_and_host_wires() {
    let mut s = machine();
    s.bus_mut().load_sram(0, &[0x42]);
    s.bus_mut().gpio[PortId::A.index()].set_external(3, Some(true));
    s.run_until(Tick(20));
    s.reset().unwrap();
    assert_eq!(s.current_tick(), Tick(20));
    assert_eq!(s.peek(0x2000_0000, 1), Some(0x42));
    assert_eq!(s.bus().gpio[0].external_inputs()[3], Some(true));
}

#[test]
fn software_reset_sets_sftrstf_and_rmvf_clears_flags() {
    let mut s = machine();
    let csr = 0x4002_1060;
    s.scs_mut().write(0xe000_ed0c, 0x05fa_0004, 0);
    s.step_one();
    assert_ne!(s.bus_mut().read32(&(), csr).unwrap() & (1 << 28), 0);
    s.bus_mut().write32(&(), csr, 1 << 23).unwrap();
    assert_eq!(s.bus_mut().read32(&(), csr).unwrap() & 0xfe00_0000, 0);
}

#[test]
fn system_reset_keeps_queued_host_rx_frame() {
    let mut s = machine();
    s.bus_mut().write32(&(), 0x4002_1034, 1).unwrap();
    s.bus_mut().write32(&(), 0x4002_103c, 1 << 17).unwrap();
    s.bus_mut().write32(&(), 0x4000_440c, 16).unwrap();
    s.bus_mut().write32(&(), 0x4000_4400, 1 | 1 << 2).unwrap();
    s.bus_mut().write32(&(), 0x5000_0000, 0xebff_ffbf).unwrap();
    s.bus_mut().write32(&(), 0x5000_0020, 1 << 12).unwrap();
    assert!(s.push_rx_on_pin(PortId::A, 3, 0x5a, Tick(40)));
    s.run_until(Tick(10));
    s.reset().unwrap();
    s.bus_mut().write32(&(), 0x4002_103c, 1 << 17).unwrap();
    s.bus_mut().write32(&(), 0x4000_440c, 16).unwrap();
    s.bus_mut().write32(&(), 0x4000_4400, 1 | 1 << 2).unwrap();
    s.run_until(Tick(250));
    assert_eq!(s.peek(0x4000_4424, 4), Some(0x5a));
}

#[test]
fn dmamux_and_bonded_pads_match_rm0444() {
    assert_eq!((dma_map::LPUART1_RX, dma_map::LPUART1_TX), (14, 15));
    let mut s = machine();
    s.bus_mut().gpio[PortId::D.index()].set_external(7, Some(true));
    s.bus_mut().gpio[PortId::D.index()].set_external(8, Some(true));
    assert_eq!(s.bus().gpio[PortId::D.index()].external_inputs()[7], None);
    assert_eq!(
        s.bus().gpio[PortId::D.index()].external_inputs()[8],
        Some(true)
    );
}

#[test]
fn rx_requires_selected_pad_alternate_function() {
    let mut s = machine();
    let b = s.bus_mut();
    b.write32(&(), 0x4002_1034, 1).unwrap();
    b.write32(&(), 0x4002_103c, 1 << 17).unwrap();
    b.write32(&(), 0x4000_440c, 16).unwrap();
    b.write32(&(), 0x4000_4400, 1 | 1 << 2).unwrap();
    assert!(!s.inject_rx_on_pin(PortId::A, 3, 0x41));
    s.bus_mut().write32(&(), 0x5000_0000, 0xebff_ffbf).unwrap();
    s.bus_mut().write32(&(), 0x5000_0020, 1 << 12).unwrap();
    assert!(s.inject_rx_on_pin(PortId::A, 3, 0x41));
    assert!(!s.push_rx_on_pin(PortId::B, 7, 0x42, Tick(30)));
}

#[test]
fn txe_isr_clears_source_without_spurious_reentry() {
    let mut s = Stm32g071System::new(None);
    let mut image = vec![0xff; 0x200];
    image[..4].copy_from_slice(&0x2000_9000u32.to_le_bytes());
    image[4..8].copy_from_slice(&0x0800_0041u32.to_le_bytes());
    image[44 * 4..44 * 4 + 4].copy_from_slice(&0x0800_0081u32.to_le_bytes());
    image[0x40..0x44].copy_from_slice(&[0x00, 0xbf, 0xfe, 0xe7]);
    let handler: [u16; 6] = [0x4802, 0x2141, 0x6281, 0x2109, 0x6001, 0x4770];
    for (i, insn) in handler.iter().enumerate() {
        image[0x80 + i * 2..0x82 + i * 2].copy_from_slice(&insn.to_le_bytes());
    }
    image[0x8c..0x90].copy_from_slice(&0x4000_4400u32.to_le_bytes());
    s.bus_mut().load_flash(0, &image);
    s.reset().unwrap();
    s.scs_mut().write(0xe000_e100, 1 << 28, 0);
    let b = s.bus_mut();
    b.write32(&(), 0x4002_1034, 1).unwrap();
    b.write32(&(), 0x4002_103c, 1 << 17).unwrap();
    b.write32(&(), 0x5000_0000, 0xebff_ffef).unwrap();
    b.write32(&(), 0x5000_0020, 1 << 8).unwrap();
    b.write32(&(), 0x4000_440c, 16).unwrap();
    b.write32(&(), 0x4000_4400, 1 | 1 << 3 | 1 << 7).unwrap();
    s.run_until(Tick(500));
    assert_eq!(s.cpu().ipsr, 0);
    assert_eq!(s.bus_mut().take_tx_on_pin(PortId::A, 2).len(), 1);
}

#[test]
fn sevonpend_wakes_wfe_for_new_masked_irq() {
    let mut s = Stm32g071System::new(None);
    let mut image = vec![0xff; 0x100];
    image[..4].copy_from_slice(&0x2000_9000u32.to_le_bytes());
    image[4..8].copy_from_slice(&0x0800_0041u32.to_le_bytes());
    image[0x40..0x46].copy_from_slice(&[0x20, 0xbf, 0x07, 0x20, 0xfe, 0xe7]);
    s.bus_mut().load_flash(0, &image);
    s.reset().unwrap();
    s.scs_mut().write(0xe000_ed10, 1 << 4, 0);
    s.step_one();
    assert_eq!(s.cpu().pc, 0x0800_0042);
    s.bus_mut().write32(&(), 0x4002_103c, 1 << 17).unwrap();
    s.bus_mut()
        .write32(&(), 0x4000_4400, 1 | 1 << 3 | 1 << 7)
        .unwrap();
    s.step_one();
    assert_eq!(s.cpu().r[0], 7);
    assert!(s.halt_reason().is_none());
}

#[test]
fn sevonpend_wakes_wfe_for_masked_systick() {
    use essiun_cortex_m::v6m::scs::Exception;
    let mut s = Stm32g071System::new(None);
    let mut image = vec![0xff; 0x100];
    image[..4].copy_from_slice(&0x2000_9000u32.to_le_bytes());
    image[4..8].copy_from_slice(&0x0800_0041u32.to_le_bytes());
    image[0x40..0x46].copy_from_slice(&[0x20, 0xbf, 0x07, 0x20, 0xfe, 0xe7]);
    s.bus_mut().load_flash(0, &image);
    s.reset().unwrap();
    s.scs_mut().write(0xe000_ed10, 1 << 4, 0);
    s.cpu_mut().primask = true;
    s.step_one();
    s.scs_mut().scb.set_pending(Exception::SysTick);
    s.step_one();
    assert_eq!(s.cpu().r[0], 7);
}
