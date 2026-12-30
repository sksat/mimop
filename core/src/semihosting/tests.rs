use super::*;
use proptest::prelude::*;

struct Mem(Vec<u8>);
impl RttMemory for Mem {
    fn read_memory(&self, addr: u32, buf: &mut [u8]) -> usize {
        let Some(src) = self.0.get(addr as usize..) else {
            return 0;
        };
        let n = src.len().min(buf.len());
        buf[..n].copy_from_slice(&src[..n]);
        n
    }
    fn write_memory(&mut self, addr: u32, data: &[u8]) -> usize {
        let Some(dst) = self.0.get_mut(addr as usize..) else {
            return 0;
        };
        let n = dst.len().min(data.len());
        dst[..n].copy_from_slice(&data[..n]);
        n
    }
}
fn put(mem: &mut Mem, at: usize, words: &[u32]) {
    for (i, w) in words.iter().enumerate() {
        mem.0[at + i * 4..at + i * 4 + 4].copy_from_slice(&w.to_le_bytes());
    }
}
fn word(mem: &Mem, at: usize) -> u32 {
    u32::from_le_bytes(mem.0[at..at + 4].try_into().unwrap())
}
fn setup() -> (Semihost, Mem) {
    (Semihost::new("arg", 125_000_000, 0), Mem(vec![0; 70000]))
}
fn ret(s: &mut Semihost, op: u32, param: u32, m: &mut Mem) -> u32 {
    match s.service(op, param, m, Tick(250_000_000)) {
        Action::Return(v) => v,
        x => panic!("{x:?}"),
    }
}
#[test]
fn streams_and_features_have_independent_offsets() {
    let (mut s, mut m) = setup();
    m.0[100..103].copy_from_slice(b":tt");
    put(&mut m, 0, &[100, 4, 3]);
    let stdout = ret(&mut s, SYS_OPEN, 0, &mut m);
    put(&mut m, 20, &[stdout]);
    assert_eq!(ret(&mut s, SYS_ISTTY, 20, &mut m), 1);
    m.0[110..131].copy_from_slice(b":semihosting-features");
    put(&mut m, 0, &[110, 0, 21]);
    let a = ret(&mut s, SYS_OPEN, 0, &mut m);
    let b = ret(&mut s, SYS_OPEN, 0, &mut m);
    put(&mut m, 0, &[a, 200, 2]);
    assert_eq!(ret(&mut s, SYS_READ, 0, &mut m), 0);
    assert_eq!(&m.0[200..202], b"SH");
    put(&mut m, 0, &[b, 210, 5]);
    assert_eq!(ret(&mut s, SYS_READ, 0, &mut m), 0);
    assert_eq!(&m.0[210..215], b"SHFB\x03");
    put(&mut m, 20, &[b]);
    assert_eq!(ret(&mut s, SYS_FLEN, 20, &mut m), 5);
    assert_eq!(ret(&mut s, SYS_ISTTY, 20, &mut m), 0);
    put(&mut m, 0, &[a, 0]);
    assert_eq!(ret(&mut s, SYS_SEEK, 0, &mut m), 0);
    assert_eq!(ret(&mut s, SYS_CLOSE, 20, &mut m), 0);
    assert_eq!(ret(&mut s, SYS_CLOSE, 20, &mut m), u32::MAX);
    assert_eq!(ret(&mut s, SYS_ERRNO, 0, &mut m), 9);
    m.0[300..303].copy_from_slice(b"hi\n");
    put(&mut m, 0, &[stdout, 300, 3]);
    assert_eq!(ret(&mut s, SYS_WRITE, 0, &mut m), 0);
    assert_eq!(s.take_stdout(), b"hi\n");
}
#[test]
fn command_line_and_virtual_time_are_deterministic() {
    let (mut s, mut m) = setup();
    put(&mut m, 0, &[300, 3]);
    assert_eq!(ret(&mut s, SYS_GET_CMDLINE, 0, &mut m), u32::MAX);
    put(&mut m, 0, &[300, 4]);
    assert_eq!(ret(&mut s, SYS_GET_CMDLINE, 0, &mut m), 0);
    assert_eq!(&m.0[300..304], b"arg\0");
    assert_eq!(word(&m, 4), 3);
    assert_eq!(ret(&mut s, SYS_CLOCK, 0, &mut m), 200);
    assert_eq!(ret(&mut s, SYS_TIME, 0, &mut m), 2);
    assert_eq!(ret(&mut s, SYS_TICKFREQ, 0, &mut m), 125_000_000);
    assert_eq!(ret(&mut s, SYS_ELAPSED, 400, &mut m), 0);
    assert_eq!(word(&m, 400), 250_000_000);
}
#[test]
fn output_errors_and_exits() {
    let (mut s, mut m) = setup();
    m.0[100..102].copy_from_slice(b"x\0");
    assert_eq!(ret(&mut s, SYS_WRITE0, 100, &mut m), 0);
    assert_eq!(s.take_stdout(), b"x");
    assert_eq!(ret(&mut s, SYS_WRITE0, 69999, &mut m), 0);
    m.0[110..113].copy_from_slice(b":tt");
    put(&mut m, 0, &[110, 4, 3]);
    let handle = ret(&mut s, SYS_OPEN, 0, &mut m);
    put(&mut m, 0, &[handle, 69999, 8]);
    assert_eq!(ret(&mut s, SYS_WRITE, 0, &mut m), 8);
    assert_eq!(ret(&mut s, SYS_READC, 0, &mut m), u32::MAX);
    put(&mut m, 20, &[u32::MAX]);
    assert_eq!(ret(&mut s, SYS_ISERROR, 20, &mut m), 1);
    put(&mut m, 20, &[(-2i32) as u32]);
    assert_eq!(ret(&mut s, SYS_ISERROR, 20, &mut m), 1);
    put(&mut m, 20, &[0]);
    assert_eq!(ret(&mut s, SYS_ISERROR, 20, &mut m), 0);
    for op in [SYS_ENSURE, SYS_TMPNAM, SYS_REMOVE, SYS_RENAME, SYS_SYSTEM] {
        assert_eq!(ret(&mut s, op, 0, &mut m), u32::MAX);
    }
    put(&mut m, 0, &[ADP_STOPPED_APPLICATION_EXIT, 7]);
    assert_eq!(
        s.service(SYS_EXIT_EXTENDED, 0, &mut m, Tick(0)),
        Action::Exit(ExitRequest {
            reason: ADP_STOPPED_APPLICATION_EXIT,
            subcode: Some(7)
        })
    );
    assert_eq!(
        ExitRequest {
            reason: ADP_STOPPED_APPLICATION_EXIT,
            subcode: Some(7)
        }
        .status()
        .0,
        7
    );
    assert_eq!(
        ExitRequest {
            reason: ADP_STOPPED_RUN_TIME_ERROR_UNKNOWN,
            subcode: None
        }
        .status()
        .0,
        1
    );
}

#[test]
fn tty_modes_stdin_stderr_and_heapinfo() {
    let (mut s, mut m) = setup();
    m.0[100..103].copy_from_slice(b":tt");
    put(&mut m, 0, &[100, 0, 3]);
    let stdin = ret(&mut s, SYS_OPEN, 0, &mut m);
    put(&mut m, 0, &[stdin, 300, 5]);
    assert_eq!(ret(&mut s, SYS_READ, 0, &mut m), 5);
    put(&mut m, 0, &[100, 8, 3]);
    let stderr = ret(&mut s, SYS_OPEN, 0, &mut m);
    m.0[300..303].copy_from_slice(b"err");
    put(&mut m, 0, &[stderr, 300, 3]);
    assert_eq!(ret(&mut s, SYS_WRITE, 0, &mut m), 0);
    assert_eq!(s.take_stderr(), b"err");
    m.0[310] = b'!';
    assert_eq!(ret(&mut s, SYS_WRITEC, 310, &mut m), 0);
    assert_eq!(s.take_stdout(), b"!");
    put(&mut m, 0, &[400]);
    m.0[400..416].fill(0xff);
    assert_eq!(ret(&mut s, SYS_HEAPINFO, 0, &mut m), 0);
    assert_eq!(&m.0[400..416], &[0; 16]);
    assert_eq!(ret(&mut s, 0xffff, 0, &mut m), u32::MAX);
    assert_eq!(ret(&mut s, 0xffff, 0, &mut m), u32::MAX);
    assert_eq!(
        s.take_warnings(),
        vec!["unknown operation (0xffff) is not supported"]
    );
    // Hosts drain after every call; an op already reported stays silent.
    assert_eq!(ret(&mut s, 0xffff, 0, &mut m), u32::MAX);
    assert!(s.take_warnings().is_empty());
}

#[test]
fn repeated_service_has_identical_results() {
    let (mut a, mut ma) = setup();
    let (mut b, mut mb) = setup();
    for (op, param) in [
        (SYS_CLOCK, 0),
        (SYS_TIME, 0),
        (SYS_ELAPSED, 100),
        (SYS_TICKFREQ, 0),
        (0xffff, 0),
    ] {
        assert_eq!(
            a.service(op, param, &mut ma, Tick(12345)),
            b.service(op, param, &mut mb, Tick(12345))
        );
    }
    assert_eq!(ma.0, mb.0);
    assert_eq!(a.take_warnings(), b.take_warnings());
}

#[test]
fn write0_scan_limit_and_exit_diagnostics() {
    let (mut s, mut m) = setup();
    m.0[1000..1000 + 65536].fill(b'a');
    assert_eq!(ret(&mut s, SYS_WRITE0, 1000, &mut m), u32::MAX);
    assert!(s.take_stdout().is_empty());
    assert_eq!(ret(&mut s, SYS_ERRNO, 0, &mut m), 22);
    assert_eq!(
        ExitRequest {
            reason: ADP_STOPPED_APPLICATION_EXIT,
            subcode: Some(256)
        }
        .status()
        .0,
        1
    );
    assert!(
        ExitRequest {
            reason: ADP_STOPPED_RUN_TIME_ERROR_UNKNOWN,
            subcode: None
        }
        .status()
        .1
        .unwrap()
        .contains("RunTimeErrorUnknown")
    );
}

#[test]
fn invalid_paths_tty_position_and_old_exit() {
    let (mut s, mut m) = setup();
    m.0[100..104].copy_from_slice(b"file");
    put(&mut m, 0, &[100, 0, 4]);
    assert_eq!(ret(&mut s, SYS_OPEN, 0, &mut m), u32::MAX);
    assert_eq!(ret(&mut s, SYS_ERRNO, 0, &mut m), 2);
    m.0[100..103].copy_from_slice(b":tt");
    put(&mut m, 0, &[100, 4, 3]);
    let h = ret(&mut s, SYS_OPEN, 0, &mut m);
    put(&mut m, 20, &[h]);
    assert_eq!(ret(&mut s, SYS_FLEN, 20, &mut m), u32::MAX);
    put(&mut m, 0, &[h, 0]);
    assert_eq!(ret(&mut s, SYS_SEEK, 0, &mut m), u32::MAX);
    assert_eq!(
        s.service(SYS_EXIT, ADP_STOPPED_APPLICATION_EXIT, &mut m, Tick(0)),
        Action::Exit(ExitRequest {
            reason: ADP_STOPPED_APPLICATION_EXIT,
            subcode: None
        })
    );
}

#[test]
fn one_word_argument_blocks_reject_unreadable_memory() {
    let (mut s, mut m) = setup();
    for op in [SYS_CLOSE, SYS_ISERROR, SYS_ISTTY, SYS_FLEN] {
        assert_eq!(ret(&mut s, op, 70000, &mut m), u32::MAX);
        assert_eq!(ret(&mut s, SYS_ERRNO, 0, &mut m), INVAL);
    }
}

#[test]
fn features_read_after_seek_past_eof_returns_all_bytes_unread() {
    let (mut s, mut m) = setup();
    m.0[100..121].copy_from_slice(b":semihosting-features");
    put(&mut m, 0, &[100, 0, 21]);
    let handle = ret(&mut s, SYS_OPEN, 0, &mut m);
    put(&mut m, 0, &[handle, 1000]);
    assert_eq!(ret(&mut s, SYS_SEEK, 0, &mut m), 0);
    put(&mut m, 0, &[handle, 200, 4]);
    assert_eq!(ret(&mut s, SYS_READ, 0, &mut m), 4);
}

#[test]
fn run_accepts_dyn_semihost_board() {
    use crate::{
        assert_dsl::MemWidth,
        board::{GpioSnapshot, LedStates, LoadResult, Registers, UnimplementedRegisters},
    };

    struct Stub {
        mem: Mem,
        pending: bool,
        result: Option<u32>,
    }
    impl RttMemory for Stub {
        fn read_memory(&self, addr: u32, buf: &mut [u8]) -> usize {
            self.mem.read_memory(addr, buf)
        }
        fn write_memory(&mut self, addr: u32, data: &[u8]) -> usize {
            self.mem.write_memory(addr, data)
        }
    }
    impl SemihostTarget for Stub {
        fn semihost_pending(&self) -> Option<CoreId> {
            self.pending.then_some(0)
        }
        fn semihost_args(&self, _: CoreId) -> (u32, u32) {
            (SYS_TICKFREQ, 0)
        }
        fn semihost_complete(&mut self, _: CoreId, r0: u32) {
            self.pending = false;
            self.result = Some(r0);
        }
    }
    impl crate::board::BoardDebug for Stub {
        fn cpu_registers(&self) -> Box<dyn Registers> {
            Box::new(UnimplementedRegisters::default())
        }
        fn read_memory(&self, _: u64, _: MemWidth) -> Option<u64> {
            None
        }
    }
    impl crate::board_io::BoardSignals for Stub {
        fn drain_uart_tx(&mut self, _: u8) -> Vec<u8> {
            vec![]
        }
        fn led_states(&self) -> LedStates {
            LedStates::None
        }
        fn gpio_output_state(&self) -> GpioSnapshot {
            GpioSnapshot {
                output: 0,
                output_enable: 0,
                pin_count: 0,
            }
        }
    }
    impl BoardSystem for Stub {
        fn load_elf(&mut self, _: &[u8]) -> Result<LoadResult, String> {
            Err("stub".into())
        }
        fn step_one(&mut self) -> bool {
            false
        }
        fn run_until(&mut self, _: Tick) {}
        fn is_halted(&self) -> bool {
            false
        }
        fn halt_reason(&self) -> Option<&str> {
            None
        }
        fn current_tick(&self) -> Tick {
            Tick(0)
        }
        fn sys_clk_hz(&self) -> u64 {
            125_000_000
        }

        fn debug_summary(&self) -> String {
            String::new()
        }
    }
    let mut board = Stub {
        mem: Mem(vec![0; 16]),
        pending: true,
        result: None,
    };
    let dyn_board: &mut dyn SemihostBoard = &mut board;
    let mut service = Semihost::new("", 125_000_000, 0);
    assert_eq!(
        run_semihosting_until(dyn_board, &mut service, Tick(1)),
        SemihostStop::Call(0)
    );
    assert_eq!(board.result, Some(125_000_000));

    // A call reached exactly at the limit belongs to the next run: a
    // timeout must win over an exit issued at the deadline.
    board.pending = true;
    board.result = None;
    let dyn_board: &mut dyn SemihostBoard = &mut board;
    assert_eq!(
        run_semihosting_until(dyn_board, &mut service, Tick(0)),
        SemihostStop::Limit
    );
    assert_eq!(board.result, None);
}

#[test]
fn pointer_failures_and_transfer_limits() {
    let (mut s, mut m) = setup();
    for (op, ptr) in [
        (SYS_WRITEC, 70000),
        (SYS_WRITE0, 70000),
        (SYS_GET_CMDLINE, 70000),
        (SYS_HEAPINFO, 70000),
        (SYS_ELAPSED, 70000),
        (SYS_SEEK, 70000),
        (SYS_CLOSE, 70000),
        (SYS_ISERROR, 70000),
        (SYS_ISTTY, 70000),
        (SYS_FLEN, 70000),
    ] {
        assert_eq!(ret(&mut s, op, ptr, &mut m), u32::MAX);
        assert_eq!(ret(&mut s, SYS_ERRNO, 0, &mut m), INVAL);
    }
    for op in [SYS_OPEN, SYS_READ, SYS_WRITE] {
        assert_eq!(ret(&mut s, op, 70000, &mut m), u32::MAX);
        assert_eq!(ret(&mut s, SYS_ERRNO, 0, &mut m), INVAL);
    }
    put(&mut m, 0, &[69999, 4]);
    assert_eq!(ret(&mut s, SYS_GET_CMDLINE, 0, &mut m), u32::MAX);
    put(&mut m, 0, &[100, 3]);
    assert_eq!(ret(&mut s, SYS_GET_CMDLINE, 0, &mut m), u32::MAX);
    put(&mut m, 0, &[69999]);
    assert_eq!(ret(&mut s, SYS_HEAPINFO, 0, &mut m), u32::MAX);
    put(&mut m, 0, &[100, 0, 257]);
    assert_eq!(ret(&mut s, SYS_OPEN, 0, &mut m), u32::MAX);
    put(&mut m, 0, &[70000, 0, 3]);
    assert_eq!(ret(&mut s, SYS_OPEN, 0, &mut m), u32::MAX);
    m.0[100..121].copy_from_slice(b":semihosting-features");
    for mode in [2, 3, 11] {
        put(&mut m, 0, &[100, mode, 21]);
        assert_eq!(ret(&mut s, SYS_OPEN, 0, &mut m), u32::MAX);
        assert_eq!(ret(&mut s, SYS_ERRNO, 0, &mut m), INVAL);
    }
    put(&mut m, 0, &[100, 0, 21]);
    let features = ret(&mut s, SYS_OPEN, 0, &mut m);
    put(&mut m, 0, &[features, 70000, 1]);
    assert_eq!(ret(&mut s, SYS_READ, 0, &mut m), u32::MAX);
    assert_eq!(ret(&mut s, SYS_ERRNO, 0, &mut m), INVAL);
    put(&mut m, 0, &[features, 200, 65537]);
    assert_eq!(ret(&mut s, SYS_READ, 0, &mut m), 65532);
    m.0[100..103].copy_from_slice(b":tt");
    put(&mut m, 0, &[100, 12, 3]);
    assert_eq!(ret(&mut s, SYS_OPEN, 0, &mut m), u32::MAX);
    assert_eq!(ret(&mut s, SYS_ERRNO, 0, &mut m), INVAL);
    put(&mut m, 0, &[100, 4, 3]);
    let out = ret(&mut s, SYS_OPEN, 0, &mut m);
    put(&mut m, 0, &[out, 300, 65537]);
    assert_eq!(ret(&mut s, SYS_WRITE, 0, &mut m), 1);
    assert_eq!(s.take_stdout().len(), 65536);
    put(&mut m, 0, &[out, 69999, 8]);
    assert_eq!(ret(&mut s, SYS_WRITE, 0, &mut m), 8);
    assert_eq!(ret(&mut s, SYS_ERRNO, 0, &mut m), INVAL);
    assert_eq!(
        s.service(SYS_EXIT_EXTENDED, 70000, &mut m, Tick(0)),
        Action::Exit(ExitRequest {
            reason: ADP_STOPPED_RUN_TIME_ERROR_UNKNOWN,
            subcode: None
        })
    );
    assert!(
        s.take_warnings()
            .iter()
            .any(|w| w.contains("SYS_EXIT_EXTENDED argument block at 0x11170 is unreadable"))
    );
}

#[test]
fn refused_paths_and_ops_warn_once() {
    let (mut s, mut m) = setup();
    for op in [
        SYS_SYSTEM, SYS_REMOVE, SYS_RENAME, SYS_TMPNAM, SYS_ENSURE, 0xff,
    ] {
        ret(&mut s, op, 0, &mut m);
        ret(&mut s, op, 0, &mut m);
    }
    for path in [b"foo.txt".as_slice(), b"bar.txt"] {
        m.0[100..100 + path.len()].copy_from_slice(path);
        put(&mut m, 0, &[100, 0, path.len() as u32]);
        ret(&mut s, SYS_OPEN, 0, &mut m);
        ret(&mut s, SYS_OPEN, 0, &mut m);
    }
    let warnings = s.take_warnings();
    assert_eq!(warnings.len(), 8);
    assert!(
        warnings
            .iter()
            .any(|w| w.contains("SYS_SYSTEM (0x12) is not supported"))
    );
    assert!(
        warnings
            .iter()
            .any(|w| w.contains("SYS_OPEN \"foo.txt\" refused"))
    );
    assert!(s.take_warnings().is_empty());
    for i in 0..20u8 {
        m.0[100] = i;
        put(&mut m, 0, &[100, 0, 1]);
        ret(&mut s, SYS_OPEN, 0, &mut m);
    }
    let warnings = s.take_warnings();
    assert_eq!(
        warnings
            .iter()
            .filter(|w| w.starts_with("SYS_OPEN"))
            .count(),
        14
    );
    assert_eq!(
        warnings
            .iter()
            .filter(|w| w == &&"further refused opens suppressed".to_string())
            .count(),
        1
    );
}

proptest! {
    #[test]
    fn arbitrary_service_sequences_do_not_panic_and_transfers_are_bounded(
        memory in proptest::collection::vec(any::<u8>(), 0..128),
        calls in proptest::collection::vec((
            prop_oneof![any::<u32>(), Just(SYS_OPEN), Just(SYS_SEEK), Just(SYS_READ), Just(SYS_WRITE), Just(SYS_CLOSE), Just(SYS_ISERROR), Just(SYS_ISTTY), Just(SYS_FLEN), Just(SYS_GET_CMDLINE), Just(SYS_HEAPINFO), Just(SYS_ELAPSED), Just(SYS_WRITEC), Just(SYS_WRITE0), Just(SYS_EXIT_EXTENDED), Just(SYS_EXIT), Just(SYS_CLOCK), Just(SYS_TIME), Just(SYS_TICKFREQ), Just(SYS_READC), Just(SYS_ERRNO)],
            any::<u32>(), any::<u32>(), any::<u32>(), any::<u32>()
        ), 0..24),
    ) {
        let mut service = Semihost::new("arg", 125_000_000, 0);
        let mut mem = Mem(memory);
        for (op, param, handle, buffer, requested) in calls {
            if mem.0.len() >= 12 {
                put(&mut mem, 0, &[handle, buffer, requested]);
            } else if mem.0.len() >= 4 {
                put(&mut mem, 0, &[handle]);
            }
            let abi_param = if matches!(op, SYS_CLOSE | SYS_ISERROR | SYS_ISTTY | SYS_FLEN)
                && mem.0.len() >= 4
            {
                0 // r1 points at the one-word block containing `handle`.
            } else {
                param
            };
            let result = service.service(op, abi_param, &mut mem, Tick(u64::from(requested)));
            if matches!(op, SYS_WRITE | SYS_READ)
                && let Action::Return(unread) = result
                && unread != u32::MAX
                && param == 0
                && mem.0.len() >= 12
            {
                prop_assert!(unread <= requested);
            }
        }
    }


    #[test]
    fn features_seek_and_read_are_bounded(offset in any::<u32>(), requested in 0u32..128) {
        let (mut service, mut mem) = setup();
        mem.0[100..121].copy_from_slice(b":semihosting-features");
        put(&mut mem, 0, &[100, 0, 21]);
        let handle = ret(&mut service, SYS_OPEN, 0, &mut mem);
        put(&mut mem, 0, &[handle, offset]);
        prop_assert_eq!(ret(&mut service, SYS_SEEK, 0, &mut mem), 0);
        put(&mut mem, 0, &[handle, 200, requested]);
        let unread = ret(&mut service, SYS_READ, 0, &mut mem);
        prop_assert!(unread <= requested);
        if offset >= FEATURES.len() as u32 {
            prop_assert_eq!(unread, requested);
        }
    }
}
