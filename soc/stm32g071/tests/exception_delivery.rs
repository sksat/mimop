use essiun_stm32g071::system::Stm32g071System;

fn boot(code: &[u8]) -> Stm32g071System {
    let mut s = Stm32g071System::new(None);
    let mut image = vec![0xff; 0x100];
    image[..4].copy_from_slice(&0x2000_9000u32.to_le_bytes());
    image[4..8].copy_from_slice(&0x0800_0041u32.to_le_bytes());
    image[0x40..0x40 + code.len()].copy_from_slice(code);
    s.bus_mut().load_flash(0, &image);
    s.reset().unwrap();
    s
}

#[test]
fn reset_and_sysresetreq() {
    let mut s = boot(&[0x00, 0xbf]);
    assert_eq!(s.cpu().pc, 0x0800_0040);
    s.step_one();
    assert_eq!(s.current_tick().0, 1);
    let now = s.current_tick().0;
    s.scs_mut().write(0xe000_ed0c, 0x05fa_0004, now);
    s.step_one();
    assert_eq!(s.current_tick().0, 1);
    assert_eq!(s.cpu().pc, 0x0800_0040);
}

#[test]
fn unmapped_load_pends_hardfault() {
    // ldr r0, [r1]; r1 is deliberately unmapped.
    let mut s = boot(&[0x08, 0x68]);
    s.cpu_mut().r[1] = 0x6000_0000;
    s.set_fault_policy(essiun_core::board::FaultPolicy::HaltBeforeDelivery);
    s.step_one();
    assert!(s.halt_reason().unwrap().contains("Unmapped"));
}

#[test]
fn systick_and_pendsv_vector_through_scs() {
    let mut s = boot(&[0x00, 0xbf, 0xfe, 0xe7]);
    s.bus_mut()
        .load_flash(15 * 4, &0x0800_0081u32.to_le_bytes());
    s.bus_mut()
        .load_flash(14 * 4, &0x0800_0091u32.to_le_bytes());
    s.scs_mut().write(0xe000_e014, 1, 0);
    s.scs_mut().write(0xe000_e010, 7, 0);
    s.step_one();
    s.step_one();
    assert_eq!(s.cpu().pc, 0x0800_0080);
    assert_eq!(s.cpu().ipsr, 15);
    let mut p = boot(&[0x00, 0xbf]);
    p.bus_mut()
        .load_flash(14 * 4, &0x0800_0091u32.to_le_bytes());
    p.bus_mut().load_flash(0x90, &[0x00, 0xbf]);
    p.scs_mut().write(0xe000_ed04, 1 << 28, 0);
    p.step_one();
    assert_eq!(p.cpu().pc, 0x0800_0092);
    assert_eq!(p.cpu().ipsr, 14);
}

#[test]
fn svc_and_hardfault_delivery_and_lockup() {
    let mut svc = boot(&[0x00, 0xdf]);
    svc.bus_mut()
        .load_flash(11 * 4, &0x0800_0081u32.to_le_bytes());
    svc.step_one();
    assert_eq!(svc.cpu().ipsr, 11);
    let mut hf = boot(&[0x08, 0x68]);
    hf.bus_mut()
        .load_flash(3 * 4, &0x0800_0081u32.to_le_bytes());
    hf.cpu_mut().r[1] = 0x6000_0000;
    hf.step_one();
    assert_eq!(hf.cpu().ipsr, 3);
    let mut lock = boot(&[0x08, 0x68]);
    lock.bus_mut().load_flash(3 * 4, &0u32.to_le_bytes());
    lock.cpu_mut().r[1] = 0x6000_0000;
    lock.step_one();
    assert!(lock.halt_reason().unwrap().contains("lockup"));
}

#[test]
fn unaligned_load_delivers_hardfault() {
    let mut s = boot(&[0x08, 0x68]);
    s.bus_mut().load_flash(3 * 4, &0x0800_0081u32.to_le_bytes());
    s.cpu_mut().r[1] = 0x2000_0001;
    s.step_one();
    assert_eq!(s.cpu().ipsr, 3);
}

#[test]
fn usart2_txe_reaches_nvic_irq28() {
    use essiun_core::bus::BusAccessor;
    let mut s = boot(&[0x00, 0xbf]);
    s.bus_mut()
        .load_flash((16 + 28) * 4, &0x0800_0081u32.to_le_bytes());
    s.bus_mut().load_flash(0x80, &[0x00, 0xbf]);
    s.bus_mut().write32(&(), 0x4002_103c, 1 << 17).unwrap();
    s.bus_mut().write32(&(), 0x4000_440c, 16).unwrap();
    s.bus_mut()
        .write32(&(), 0x4000_4400, 1 | 1 << 3 | 1 << 7)
        .unwrap();
    s.scs_mut().write(0xe000_e100, 1 << 28, 0);
    s.step_one();
    assert_eq!(s.cpu().ipsr, 44);
}

#[test]
fn mpu_has_eight_regions_and_enable_succeeds() {
    let mut s = boot(&[0x08, 0x60]);
    assert_eq!(s.peek(0xe000_ed90, 4), Some(0x800));
    s.cpu_mut().r[0] = 1;
    s.cpu_mut().r[1] = 0xe000_ed94;
    s.step_one();
    assert!(!s.is_halted());
    assert_eq!(s.peek(0xe000_ed94, 4), Some(1));
}

#[test]
fn sev_event_is_consumed_by_wfe_and_wfi_sleeps() {
    let mut s = boot(&[0x40, 0xbf, 0x20, 0xbf, 0x30, 0xbf]);
    s.step_one();
    s.step_one();
    s.step_one();
    assert_eq!(s.executed_instructions(), 3);
    s.step_one();
    assert_eq!(s.executed_instructions(), 3);
    assert_eq!(s.current_tick().0, 4);
}

// DDI 0419E B1.5.8: the T bit comes from the frame, and executing with T=0 is
// a HardFault in the context returned to.
#[test]
fn return_to_a_frame_without_the_thumb_bit_faults() {
    use essiun_core::{board::FaultPolicy, time::Tick};
    for unprivileged in [false, true] {
        for halt in [false, true] {
            let mut s = boot(&[0x00, 0xdf, 0x07, 0x24]); // SVC; MOVS r4,#7
            for n in [3, 11] {
                s.bus_mut().load_flash(n * 4, &0x0800_0081u32.to_le_bytes());
            }
            s.bus_mut().load_flash(0x80, &[0x70, 0x47]);
            s.cpu_mut().control = unprivileged as u8;
            s.step_one();
            assert_eq!(s.cpu().ipsr, 11);
            let xpsr = s.cpu().sp() + 28;
            s.cpu_write32(xpsr, 0).unwrap();
            if halt {
                s.set_fault_policy(FaultPolicy::HaltBeforeDelivery);
            }
            s.run_until(Tick(2));
            assert_eq!(s.cpu().r[4], 0);
            if halt {
                assert_eq!(s.halt_reason(), Some("INVSTATE on exception return"));
            } else {
                assert_eq!(s.cpu().ipsr, 3);
                let pc = s.cpu().sp() + 24;
                assert_eq!(s.peek(pc, 4), Some(0x0800_0042));
            }
        }
    }
}
