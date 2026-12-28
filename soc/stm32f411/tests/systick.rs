use essiun_core::{state::SaveState, time::Tick};
use essiun_stm32f411::system::Stm32f411System;

const CSR: u32 = 0xe000_e010;
const RVR: u32 = 0xe000_e014;
const CVR: u32 = 0xe000_e018;
const CALIB: u32 = 0xe000_e01c;

fn machine() -> Stm32f411System {
    let mut sys = Stm32f411System::new(None);
    let mut image = [0xff; 16];
    image[..4].copy_from_slice(&0x2002_0000u32.to_le_bytes());
    image[4..8].copy_from_slice(&0x0800_0009u32.to_le_bytes());
    image[8..10].copy_from_slice(&0xe7feu16.to_le_bytes()); // b .
    sys.bus_mut().load_flash(0, &image);
    sys.reset().unwrap();
    sys
}

#[test]
fn register_contract_and_reference_clock() {
    let mut s = machine();
    assert_eq!(s.cpu_read32(CSR), Ok(0));
    assert_eq!(s.cpu_read32(CALIB), Ok(12500));
    s.cpu_write32(RVR, 0xff00_0002).unwrap();
    assert_eq!(s.cpu_read32(RVR), Ok(2));
    s.cpu_write32(CSR, 5).unwrap();
    s.run_until(Tick(1));
    assert_eq!(s.cpu_read32(CVR), Ok(2));
    s.run_until(Tick(3));
    assert_eq!(s.cpu_read32(CVR), Ok(0));
    assert_eq!(s.cpu_read32(CSR), Ok(0x10005));
    assert_eq!(s.cpu_read32(CSR), Ok(5));
    s.run_until(Tick(4));
    assert_eq!(s.cpu_read32(CVR), Ok(2));
    s.cpu_write32(CVR, u32::MAX).unwrap();
    assert_eq!(s.cpu_read32(CVR), Ok(0));
    assert_eq!(s.cpu_read32(CSR), Ok(5));
    s.cpu_write32(CSR, 1).unwrap();
    let start = s.current_tick().0;
    s.run_until(Tick(start + 7));
    assert_eq!(s.cpu_read32(CVR), Ok(2));
    s.run_until(Tick(start + 16));
    assert!(s.cpu_read32(CVR).unwrap() <= 2);
    s.reset().unwrap();
    assert_eq!(s.cpu_read32(CSR), Ok(0));
}

#[test]
fn tickint_pends_at_same_tick_for_all_batch_sizes() {
    for chunk in [1, 3, 17, 1000] {
        let mut s = machine();
        s.cpu_write32(RVR, 3).unwrap();
        s.cpu_write32(CSR, 7).unwrap();
        while s.current_tick().0 < 4 {
            s.run_until(Tick((s.current_tick().0 + chunk).min(4)));
        }
        assert_ne!(s.snapshot().scs.icsr & (1 << 26), 0);
    }
    let mut s = machine();
    s.cpu_write32(RVR, 3).unwrap();
    s.cpu_write32(CSR, 7).unwrap();
    for _ in 0..4 {
        s.step_one();
    }
    assert_eq!(s.current_tick(), Tick(4));
}

#[test]
fn privileged_word_only_and_polling_trace_matches() {
    use essiun_core::bus::{BusAccessor, BusError};
    use essiun_stm32f411::{bus::Stm32f411Bus, cpu_bus::CpuBus, scs::Scs};
    let mut bus = Stm32f411Bus::new(None);
    let mut scs = Scs::new();
    let mut view = CpuBus::new(&mut bus, &mut scs, false);
    assert!(matches!(
        view.read32(&(), CSR),
        Err(BusError::PrivilegeViolation { .. })
    ));
    view.privileged = true;
    assert!(matches!(
        view.read8(&(), CSR),
        Err(BusError::Unmapped { .. })
    ));
    let trace = |chunk: u64| {
        let mut s = machine();
        s.cpu_write32(RVR, 2).unwrap();
        s.cpu_write32(CSR, 5).unwrap();
        let mut out = Vec::new();
        for end in 1..=20 {
            while s.current_tick().0 < end {
                s.run_until(Tick((s.current_tick().0 + chunk).min(end)));
            }
            out.push((
                s.current_tick(),
                s.cpu_read32(CVR).unwrap(),
                s.cpu_read32(CSR).unwrap(),
            ));
        }
        out
    };
    let reference = trace(1);
    for chunk in [3, 17, 1000] {
        assert_eq!(trace(chunk), reference);
    }
}

#[test]
fn reset_mid_count_rebases_without_rewinding_time() {
    let mut s = machine();
    s.cpu_write32(RVR, 10).unwrap();
    s.cpu_write32(CSR, 5).unwrap();
    s.run_until(Tick(4));
    assert_eq!(s.cpu_read32(CVR), Ok(7));
    s.reset().unwrap();
    assert_eq!(s.current_tick(), Tick(4));
    assert_eq!(s.cpu_read32(CSR), Ok(0));
    assert_eq!(s.cpu_read32(CVR), Ok(0));
    s.cpu_write32(RVR, 2).unwrap();
    s.cpu_write32(CSR, 5).unwrap();
    s.run_until(Tick(5));
    assert_eq!(s.cpu_read32(CVR), Ok(2));
}

#[test]
fn firmware_countflag_polling_matches_step_one_at_batch_boundaries() {
    let polling_machine = || {
        let mut s = Stm32f411System::new(None);
        let mut image = [0xff; 20];
        image[..4].copy_from_slice(&0x2002_0000u32.to_le_bytes());
        image[4..8].copy_from_slice(&0x0800_0009u32.to_le_bytes());
        for (i, insn) in [0x6802u16, 0x03d2, 0xd5fc, 0x3101, 0xe7fa]
            .iter()
            .enumerate()
        {
            image[8 + i * 2..10 + i * 2].copy_from_slice(&insn.to_le_bytes());
        }
        s.bus_mut().load_flash(0, &image);
        s.reset().unwrap();
        s.cpu_mut().r[0] = CSR;
        s.cpu_write32(RVR, 5).unwrap();
        s.cpu_write32(CSR, 5).unwrap();
        s
    };
    for chunk in [1, 3, 17, 1000, 10_000] {
        let mut stepped = polling_machine();
        let mut batched = polling_machine();
        while batched.current_tick().0 < 150 {
            batched.run_until(Tick((batched.current_tick().0 + chunk).min(150)));
            while stepped.current_tick() < batched.current_tick() {
                stepped.step_one();
            }
            assert_eq!(batched.snapshot(), stepped.snapshot(), "chunk={chunk}");
        }
        assert!(batched.cpu().r[1] > 0);
    }
}

#[test]
fn sevonpend_visible_at_wrap_in_both_loops() {
    let mut s = machine();
    s.cpu_write32(0xe000_ed10, 16).unwrap();
    s.cpu_write32(RVR, 3).unwrap();
    s.cpu_write32(CSR, 7).unwrap();
    let mut batched = s.fork().unwrap();
    batched.run_until(Tick(4));
    for _ in 0..4 {
        assert!(s.step_one());
    }
    assert!(batched.event_register());
    assert!(s.event_register());
    assert!(s.save_state().unwrap() == batched.save_state().unwrap());
}
