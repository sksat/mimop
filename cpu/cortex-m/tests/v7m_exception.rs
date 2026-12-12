use essiun_core::bus::MockBus;
use essiun_cortex_m::mainline::{CortexM3, exception::*, state::CpuState};

const BASE: u32 = 0x2000_0000;
const SP: u32 = BASE + 0x804;

struct NoFp;
impl LazyFpContext for NoFp {
    fn lspact(&self) -> bool {
        unreachable!()
    }
    fn set_lspact(&mut self, _: bool) {
        unreachable!()
    }
}

#[test]
fn fpca_cannot_request_an_extended_frame() {
    let mut state = CpuState::<CortexM3>::default();
    let mut bus = MockBus::new(BASE, 0x1000);
    state.set_sp_main(SP);
    state.set_control_bits(4);
    assert_eq!(state.control(), 0);
    assert_eq!(exc_return_for(&state), EXC_RETURN_THREAD_MSP);
    assert_eq!(
        push_exception_frame(&mut state, &mut bus, &(), 16, BASE + 1, true, false).unwrap(),
        None
    );
    assert_eq!(state.lr(), EXC_RETURN_THREAD_MSP);
    assert_eq!(state.sp(), SP - 32);
}

#[test]
fn extended_return_fails_invpc_integrity_before_unstacking() {
    let mut state = CpuState::<CortexM3>::default();
    let mut bus = MockBus::new(BASE, 0x1000);
    state.set_sp_main(SP);
    push_exception_frame(&mut state, &mut bus, &(), 16, BASE + 1, false, false).unwrap();
    let before = state.clone();
    bus.clear_log();
    for value in [0xffff_ffe1, 0xffff_ffe9, 0xffff_ffed] {
        assert!(exc_return_integrity::<CortexM3>(value).is_err());
        assert!(!exception_return(&mut state, &mut bus, &(), &mut NoFp, value, false).unwrap());
    }
    assert!(bus.access_log().is_empty());
    assert_eq!(state, before);
}

#[test]
fn stkalign_is_sampled_independently_at_entry_and_return() {
    for (entry, exit, frame, restored) in [
        (false, false, SP - 32, SP),
        (true, true, SP - 36, SP),
        (true, false, SP - 36, SP - 4),
        (false, true, SP - 32, SP),
    ] {
        let mut state = CpuState::<CortexM3>::default();
        let mut bus = MockBus::new(BASE, 0x1000);
        state.set_sp_main(SP);
        push_exception_frame(&mut state, &mut bus, &(), 16, BASE + 1, false, entry).unwrap();
        assert_eq!(state.sp(), frame);
        assert_eq!(bus.peek_u32(frame + 28) & (1 << 9) != 0, entry);
        let lr = state.lr();
        exc_return_integrity::<CortexM3>(lr).unwrap();
        assert!(exception_return(&mut state, &mut bus, &(), &mut NoFp, lr, exit).unwrap());
        assert_eq!(state.sp(), restored);
    }
}

#[test]
fn stacked_align_bit_does_not_carry_into_bit_three() {
    let mut state = CpuState::<CortexM3>::default();
    let mut bus = MockBus::new(BASE, 0x1000);
    state.set_sp_main(SP);
    push_exception_frame(&mut state, &mut bus, &(), 16, BASE + 1, false, false).unwrap();
    bus.load(SP - 4, &(1u32 << 9).to_le_bytes());
    let lr = state.lr();
    assert!(exception_return(&mut state, &mut bus, &(), &mut NoFp, lr, true).unwrap());
    assert_eq!(state.sp(), SP);
}

#[test]
fn failed_stacking_and_tail_chaining_keep_the_selected_frame_base() {
    for (align, frame) in [(false, SP - 32), (true, SP - 36)] {
        let mut state = CpuState::<CortexM3>::default();
        let mut bus = MockBus::new(BASE, 0x400);
        state.set_sp_main(SP);
        let failure = push_exception_frame(&mut state, &mut bus, &(), 16, BASE + 1, false, align)
            .unwrap_err();
        assert_eq!(state.sp(), SP);
        enter_after_failed_stacking(&mut state, &failure, 3, BASE + 1);
        assert_eq!(state.sp(), frame);
        let lr = state.lr();
        enter_tail_chained(&mut state, 17, BASE + 3, lr, BASE, false);
        assert_eq!(state.sp(), frame);
    }
}
