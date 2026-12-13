use essiun_core::bus::{BusAccessor, MockBus};
use essiun_cortex_m::mainline::MainlineProfile;
use essiun_cortex_m::mainline::exc_return::{exc_return_integrity, is_exc_return};
use essiun_cortex_m::mainline::state::ExecMode;
use essiun_cortex_m::mainline::state::{CpuState, ExclusiveTag, Registers};
use essiun_cortex_m::mainline::{CortexM4F, CortexM7, CortexM33, exception};

const BASE: u32 = 0x2000_0000;
const HANDLER: u32 = BASE + 0x201;

#[derive(Default)]
struct FpContext(bool);

impl exception::LazyFpContext for FpContext {
    fn lspact(&self) -> bool {
        self.0
    }
    fn set_lspact(&mut self, active: bool) {
        self.0 = active;
    }
}

fn setup<P: MainlineProfile>(mode: ExecMode, psp: bool, fp: bool, padding: bool) -> CpuState<P> {
    let mut state = CpuState::<P> {
        reg: {
            let mut reg = {
                let mut reg = Registers::default();
                reg.it_state = 0x8c;
                reg.exception_number = if mode == ExecMode::Handler { 7 } else { 0 };
                reg.set_mode(mode);
                reg
            };
            reg.set_sp_main(BASE + 0x800 + u32::from(padding) * 4);
            reg.set_sp_process(BASE + 0xc00 + u32::from(padding) * 4);
            reg.set_lr(0x1234_5678);
            reg.set_pc(BASE + 0x100);
            reg.set_control((u8::from(psp) * 2) | (u8::from(fp) * 4));
            reg
        },
        ..Default::default()
    };
    state.r[0..4].copy_from_slice(&[11, 22, 33, 44]);
    state.r[12] = 1212;
    state.s[..16].copy_from_slice(&[0x3f80_0000; 16]);
    state.fpscr = 0x0100_0000;
    state.local_monitor = Some(ExclusiveTag {
        addr: BASE,
        size: 4,
    });
    state
}

fn round_trip<P: MainlineProfile>(
    mode: ExecMode,
    psp: bool,
    fp: bool,
    lazy: bool,
    padding: bool,
) -> (Vec<u32>, CpuState<P>) {
    let mut state = setup::<P>(mode, psp, fp, padding);
    let mut bus = MockBus::new(BASE, 0x1000);
    let old = state.clone();
    let old_sp = state.sp();
    let lazy_area =
        exception::push_exception_frame(&mut state, &mut bus, &(), 16, HANDLER, lazy, true)
            .unwrap();
    let frame_sp = if psp && mode == ExecMode::Thread {
        state.sp_process()
    } else {
        state.sp_main()
    };
    let frame_size = if fp { 104 } else { 32 };
    assert_eq!(frame_sp, old_sp - frame_size - u32::from(padding) * 4);
    assert_eq!(lazy_area, (fp && lazy).then_some(frame_sp + 0x20));
    assert_eq!(state.it_state, 0);
    assert_eq!(state.local_monitor, None);
    assert_eq!(state.mode(), ExecMode::Handler);
    assert_eq!(state.pc(), HANDLER & !1);
    assert_eq!(state.exception_number, 16);
    assert_eq!(bus.read32(&(), frame_sp).unwrap(), 11);
    assert_eq!(bus.read32(&(), frame_sp + 24).unwrap(), old.pc());
    assert_eq!(
        bus.read32(&(), frame_sp + 28).unwrap() & (1 << 9) != 0,
        padding
    );
    let frame = (0..frame_size / 4)
        .map(|i| bus.read32(&(), frame_sp + i * 4).unwrap())
        .collect();
    let exc_return = state.lr();
    state.r[0] = 99;
    state.s[0] = 0x4000_0000;
    state.fpscr = 0;
    state.local_monitor = Some(ExclusiveTag {
        addr: BASE + 4,
        size: 4,
    });
    let mut context = FpContext(fp && lazy);
    assert!(
        exception::exception_return(&mut state, &mut bus, &(), &mut context, exc_return, true)
            .unwrap()
    );
    assert!(!context.0);
    assert_eq!(state.sp_main(), old.sp_main());
    assert_eq!(state.sp_process(), old.sp_process());
    assert_eq!(state.mode(), old.mode());
    assert_eq!(state.control(), old.control());
    assert_eq!(state.it_state, old.it_state);
    assert_eq!(state.pc(), old.pc());
    assert_eq!(state.r[0], old.r[0]);
    assert_eq!(state.local_monitor, None);
    assert_eq!(state.s[0], if fp && !lazy { old.s[0] } else { 0x4000_0000 });
    assert_eq!(state.fpscr, if fp && !lazy { old.fpscr } else { 0 });
    (frame, state)
}

#[test]
fn m4f_entry_return_all_stack_and_fp_shapes() {
    all_stack_and_fp_shapes::<CortexM4F>();
}

#[test]
fn m7_entry_return_all_stack_and_fp_shapes() {
    all_stack_and_fp_shapes::<CortexM7>();
}

fn all_stack_and_fp_shapes<P: MainlineProfile>() {
    for (mode, psp) in [
        (ExecMode::Thread, false),
        (ExecMode::Thread, true),
        (ExecMode::Handler, false),
    ] {
        for (fp, lazy) in [(false, false), (true, false), (true, true)] {
            for padding in [false, true] {
                round_trip::<P>(mode, psp, fp, lazy, padding);
            }
        }
    }
}

#[test]
fn m4f_exception_frame_ignores_stack_limit_registers() {
    let mut state = setup::<CortexM4F>(ExecMode::Thread, false, false, false);
    state.msplim = state.sp_main() - 4;
    let mut bus = MockBus::new(BASE, 0x1000);
    exception::push_exception_frame(&mut state, &mut bus, &(), 16, HANDLER, false, true).unwrap();
    assert_eq!(state.sp_main(), BASE + 0x7e0);
}

#[test]
fn m4f_exc_return_integrity_is_pure_and_exact() {
    let valid = [
        0xffff_ffe1,
        0xffff_ffe9,
        0xffff_ffed,
        0xffff_fff1,
        0xffff_fff9,
        0xffff_fffd,
    ];
    for low in 0xe0..=0xff {
        let value = 0xffff_ff00 | low;
        assert_eq!(
            exc_return_integrity::<CortexM4F>(value).is_ok(),
            valid.contains(&value)
        );
        assert!(exc_return_integrity::<CortexM33>(value).is_ok());
        assert!(is_exc_return(value));
    }
    for value in [
        0xffff_fff5,
        0xffff_ffe5,
        0xffff_ffb9,
        0xffff_fff0,
        0xffff_ffff,
    ] {
        let state = setup::<CortexM4F>(ExecMode::Thread, false, false, false);
        let before = state.clone();
        let bus = MockBus::new(BASE, 0x1000);
        assert!(exc_return_integrity::<CortexM4F>(value).is_err());
        assert_eq!(state, before);
        assert_eq!(bus.peek_u32(BASE + 0x7e0), 0);
    }
}

#[test]
fn m4f_m7_and_m33_frames_and_cpu_state_match() {
    for (mode, psp) in [
        (ExecMode::Thread, false),
        (ExecMode::Thread, true),
        (ExecMode::Handler, false),
    ] {
        for (fp, lazy) in [(false, false), (true, false), (true, true)] {
            let (m4_frame, m4) = round_trip::<CortexM4F>(mode, psp, fp, lazy, true);
            check_match(
                &m4_frame,
                &m4,
                round_trip::<CortexM7>(mode, psp, fp, lazy, true),
            );
            check_match(
                &m4_frame,
                &m4,
                round_trip::<CortexM33>(mode, psp, fp, lazy, true),
            );
        }
    }
}

fn check_match<P: MainlineProfile>(
    m4_frame: &[u32],
    m4: &CpuState<CortexM4F>,
    (other_frame, other): (Vec<u32>, CpuState<P>),
) {
    assert_eq!(m4_frame, other_frame);
    assert_eq!(m4.reg.r, other.reg.r);
    assert_eq!(m4.sp_main(), other.sp_main());
    assert_eq!(m4.sp_process(), other.sp_process());
    assert_eq!(m4.lr(), other.lr());
    assert_eq!(m4.pc(), other.pc());
    assert_eq!(m4.control(), other.control());
    assert_eq!(m4.mode(), other.mode());
    assert_eq!(m4.it_state, other.it_state);
    assert_eq!(m4.exception_number, other.exception_number);
    assert_eq!(m4.s, other.s);
    assert_eq!(m4.fpscr, other.fpscr);
}

#[test]
fn m7_stacked_d0_to_d7_and_fpscr() {
    let words: [u32; 16] = std::array::from_fn(|i| 0x3ff0_1000 + i as u32);
    let fpscr = 0xa1c0_0095;
    for lazy in [false, true] {
        let mut state = setup::<CortexM7>(ExecMode::Thread, false, true, false);
        state.s[..16].copy_from_slice(&words);
        state.fpscr = fpscr;
        let mut bus = MockBus::new(BASE, 0x1000);
        let area =
            exception::push_exception_frame(&mut state, &mut bus, &(), 16, HANDLER, lazy, true)
                .unwrap();
        let start = state.sp_main() + 0x20;
        assert_eq!(area, lazy.then_some(start));
        for (i, word) in words.into_iter().chain([fpscr]).enumerate() {
            assert_eq!(
                bus.read32(&(), start + 4 * i as u32).unwrap(),
                if lazy { 0 } else { word }
            );
        }
        let handler = [0xdead_beef; 16];
        state.s[..16].copy_from_slice(&handler);
        state.fpscr = 0x2000_0002;
        let mut context = FpContext(lazy);
        let lr = state.lr();
        assert!(
            exception::exception_return(&mut state, &mut bus, &(), &mut context, lr, true).unwrap()
        );
        assert!(!context.0);
        assert_eq!(state.s[..16], if lazy { handler } else { words });
        assert_eq!(state.fpscr, if lazy { 0x2000_0002 } else { fpscr });
    }
}
