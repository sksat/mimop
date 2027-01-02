use mimop::record::input::{Action, InputScript};
use mimop_testkit::scratch::ScratchDir;
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpStream,
    process::{Child, Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

#[path = "support/arm.rs"]
mod arm;
#[cfg(unix)]
#[path = "support/signal.rs"]
mod signal;

#[test]
fn speed_preserves_execution() {
    let dir = ScratchDir::new("live");
    let idle = dir.join("idle.bin");
    let sleep = dir.join("sleep.elf");
    std::fs::write(&idle, [0xfe, 0xe7]).unwrap();
    // STM32 can skip sleeping ticks even in debug builds.
    std::fs::write(
        &sleep,
        arm::arm_elf_image(0x0800_0000, 0x2002_0000, &[0xbf30, 0xe7fe], &[]),
    )
    .unwrap();
    let pico = ["--load-addr", "0x20000000"];
    let input = dir.join("input.toml");
    let recorded = dir.join("recorded.json");
    std::fs::write(
        &input,
        "version = 1\n[[event]]\ntick = 5\ngpio = 0\nlevel = 'high'\n",
    )
    .unwrap();
    for (firmware, board, args, factor, ticks) in [
        (
            &sleep,
            ["--board", "nucleo-f411re"],
            &[][..],
            "1",
            "4800000",
        ),
        (&idle, pico, &["--steps", "3750"][..], "0.0001", "3750"),
        (
            &idle,
            pico,
            &["--vcd", "wave.vcd", "--vcd-signals", "gpio0.in"][..],
            "0.0001",
            "3750",
        ),
    ] {
        let run = |speed| {
            let start = Instant::now();
            let output = Command::new(env!("CARGO_BIN_EXE_mimop"))
                .current_dir(dir.path())
                .arg("run")
                .arg(firmware)
                .args(board)
                .args([
                    "--verbose",
                    "--timeout",
                    &format!("{ticks}tick"),
                    "--speed",
                    speed,
                ])
                .args(args)
                .arg("--input")
                .arg(&input)
                .arg("--record-input")
                .arg(&recorded)
                .output()
                .unwrap();
            let elapsed = start.elapsed();
            let stderr = String::from_utf8(output.stderr).unwrap();
            assert!(output.status.success(), "{stderr}");
            assert!(stderr.contains(&format!("Tick: {ticks}")), "{stderr}");
            let state = stderr
                .split_once("--- Final State ---")
                .unwrap()
                .1
                .to_owned();
            (
                elapsed,
                (state, output.stdout, std::fs::read(&recorded).unwrap()),
            )
        };
        let (_, expected) = run("max");
        let (paced, actual) = run(factor);
        assert_eq!(actual, expected);
        assert!(paced >= Duration::from_millis(300), "{paced:?}");
    }
}

#[test]
fn rejects_invalid_speed() {
    for speed in ["0", "-1", "NaN", "inf", "fast"] {
        let output = Command::new(env!("CARGO_BIN_EXE_mimop"))
            .args(["run", "idle.bin", &format!("--speed={speed}")])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&output.stderr).contains("--speed"));
    }
}

#[test]
fn rejects_other_run_loops() {
    for command in ["run", "check"] {
        for option in [
            "--gdb=1234",
            "--bmp=1234",
            "--semihosting",
            #[cfg(feature = "scenario")]
            "--scenario=test.ts",
        ] {
            let output = Command::new(env!("CARGO_BIN_EXE_mimop"))
                .args([command, "idle.bin", "--speed", "1", option])
                .output()
                .unwrap();
            let error = String::from_utf8_lossy(&output.stderr);
            assert!(!output.status.success());
            assert!(
                error.contains("--speed") && error.contains(option.split('=').next().unwrap()),
                "{error}"
            );
        }
    }
}

#[test]
fn uart_validation() {
    for (cmd, spec, extra, message) in [
        ("run", "0=tcp:0.0.0.0:5", "", "loopback only"),
        ("check", "0=pty", "", "check runs without a peer"),
        ("run", "0=pty", "--uart=uart0=tcp:0", "uart0"),
        ("run", "7=file:x", "", "pico"),
        ("run", "0=file:x", "--load-state=x", "--load-state"),
        ("run", "0=file:x", "--save-state=x", "--save-state"),
        ("run", "0=file:x", "--semihosting", "--semihosting"),
        ("run", "0=file:x", "--bmp=1234", "--bmp"),
        ("run", "0=file:x", "--gdb=1234", "--gdb"),
        #[cfg(feature = "scenario")]
        ("run", "0=file:x", "--scenario=x", "--scenario"),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mimop"))
            .args([cmd, "idle.bin", "--uart", spec])
            .args(extra.split_whitespace())
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            !out.status.success() && err.contains("--uart") && err.contains(message),
            "{err}"
        );
    }
}

const DEADLINE: Duration = Duration::from_secs(90);

struct Run {
    child: Child,
    lines: mpsc::Receiver<String>,
    log: String,
}

impl Drop for Run {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Run {
    fn start(dir: &ScratchDir, args: &[&str]) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_mimop"))
            .current_dir(dir.path())
            .args(["run", "echo.elf", "--verbose"])
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let stderr = child.stderr.take().unwrap();
        let (send, lines) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(stderr).lines() {
                if send.send(line.unwrap()).is_err() {
                    break;
                }
            }
        });
        Self {
            child,
            lines,
            log: String::new(),
        }
    }

    fn until(&mut self, prefix: &str) -> String {
        let start = Instant::now();
        while let Ok(line) = self
            .lines
            .recv_timeout(DEADLINE.saturating_sub(start.elapsed()))
        {
            self.log.push_str(&line);
            self.log.push('\n');
            if let Some(value) = line.strip_prefix(prefix) {
                return value.to_owned();
            }
        }
        panic!("expected {prefix} in {}", self.log)
    }

    fn finish(mut self, code: i32) -> String {
        let start = Instant::now();
        while self.child.try_wait().unwrap().is_none() {
            assert!(start.elapsed() < DEADLINE, "{}", self.log);
            thread::sleep(Duration::from_millis(5));
        }
        for line in self.lines.iter() {
            self.log.push_str(&line);
            self.log.push('\n');
        }
        assert_eq!(
            self.child.wait().unwrap().code(),
            Some(code),
            "{}",
            self.log
        );
        let mut out = vec![];
        self.child
            .stdout
            .take()
            .unwrap()
            .read_to_end(&mut out)
            .unwrap();
        assert!(out.is_empty());
        std::mem::take(&mut self.log)
    }

    #[cfg(unix)]
    fn interrupt(&mut self) {
        assert!(signal::send("-INT", self.child.id()));
    }
}

fn connect(addr: &str) -> TcpStream {
    let s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(DEADLINE)).unwrap();
    s
}

fn receive(reader: &mut impl Read, expected: &[u8]) {
    let mut buf = vec![0; expected.len()];
    reader.read_exact(&mut buf).unwrap();
    assert_eq!(buf, expected);
}

// Thumb literal loads, then a polling loop for each UART.
fn echo(board: &str, stop: Option<u8>) -> Vec<u8> {
    let mut writes = vec![];
    let mut ports = vec![];
    let pico = board.starts_with("pico");
    if pico {
        let bases = if board == "pico" {
            writes.push((0x4000c000, 0));
            vec![0x40034000, 0x40038000]
        } else {
            vec![0x40070000]
        };
        for base in bases {
            writes.extend([
                (base + 0x24, 1),
                (base + 0x2c, 0x70),
                (base + 0x30, 0x301),
                (base, 33),
            ]);
            ports.push((base + 0x18, base, base));
        }
    } else {
        let (base, legacy) = match board {
            "blue-pill" => {
                writes.extend([(0x40021018, 0x4005), (0x40010804, 0x444444b4)]);
                (0x40013800, true)
            }
            "nucleo-f411re" | "nucleo-f446re" => {
                writes.extend([
                    (0x40023830, 1),
                    (0x40023840, 1 << 17),
                    (0x40020000, 0xa0),
                    (0x40020020, 0x7700),
                ]);
                (0x40004400, true)
            }
            "nucleo-g071rb" => {
                writes.extend([
                    (0x40021034, 1),
                    (0x4002103c, 1 << 17),
                    (0x50000000, 0xa0),
                    (0x50000020, 0x1100),
                ]);
                (0x40004400, false)
            }
            "nucleo-l476rg" => {
                writes.extend([
                    (0x4002104c, 1),
                    (0x40021058, 1 << 17),
                    (0x48000000, 0xa0),
                    (0x48000020, 0x7700),
                ]);
                (0x40004400, false)
            }
            "nucleo-h743zi2" => {
                writes.extend([
                    (0x580244e0, 8),
                    (0x580244e8, 1 << 18),
                    (0x58020c00, 0xa0000),
                    (0x58020c24, 0x77),
                ]);
                (0x40004800, false)
            }
            _ => unreachable!(),
        };
        if legacy {
            writes.extend([(base + 8, 16), (base + 12, 0x200d), (base + 4, 33)]);
            ports.push((base, base + 4, base + 4));
        } else {
            writes.extend([(base + 12, 16), (base, 13), (base + 0x28, 33)]);
            ports.push((base + 0x1c, base + 0x24, base + 0x28));
        }
    }
    let mut code = vec![];
    let mut literals = vec![];
    let load = |code: &mut Vec<u16>, literals: &mut Vec<u32>, reg: u16, value: u32| {
        let offset = 32 + literals.len() - 1 - code.len() / 2;
        code.push(0x4800 | (reg << 8) | offset as u16);
        literals.push(value);
    };
    for (addr, value) in writes {
        load(&mut code, &mut literals, 0, addr);
        load(&mut code, &mut literals, 1, value);
        code.push(0x6001); // str r1,[r0]
    }
    code.push(if pico { 0x2210 } else { 0x2220 }); // RXFE / RXNE
    let start = code.len();
    for (status, rx, tx) in ports {
        load(&mut code, &mut literals, 0, status);
        let empty = code.len() + 2;
        code.extend([0x6801, 0x4211, if pico { 0xd100 } else { 0xd000 }]);
        load(&mut code, &mut literals, 0, rx);
        code.push(0x6801);
        load(&mut code, &mut literals, 0, tx);
        code.push(0x6001);
        if let Some(byte) = stop {
            // The last frame needs time on the wire before UDF stops the clock.
            code.extend([0x2900 | u16::from(byte), 0xd103]);
            code.extend([0x23ff, 0x3b01, 0xd1fd, 0xde00]);
        }
        code[empty] |= (code.len() - empty - 2) as u16;
    }
    code.push(0xe800 - (code.len() + 2 - start) as u16);
    assert!(code.len() <= 64);
    code.resize(64, 0);
    arm::arm_elf_image(
        if pico { 0x10000000 } else { 0x08000000 },
        0x20004000,
        &code,
        &literals,
    )
}

#[test]
fn tcp_replay() {
    replay("0=tcp:0", "0.02", |run, _| {
        connect(&run.until("uart0: tcp "))
    });
}

#[cfg(unix)]
#[test]
fn pty_replay() {
    replay("0=pty:peer", "max", |run, dir| {
        run.until("uart0: waiting");
        slave(dir)
    });
}

fn recording_hint<'a>(log: &'a str, path: &str) -> &'a str {
    let prefix =
        format!("recorded input: {path} (repeat the run with it as --input and --timeout ");
    log.lines()
        .find_map(|line| line.strip_prefix(&prefix)?.strip_suffix("tick)"))
        .unwrap_or_else(|| panic!("{log}"))
}

fn replay<W: Write>(endpoint: &str, speed: &str, open: impl Fn(&mut Run, &ScratchDir) -> W) {
    for board in [
        "arduino-uno",
        "pico",
        "pico2",
        "blue-pill",
        "nucleo-f411re",
        "nucleo-f446re",
        "nucleo-g071rb",
        "nucleo-l476rg",
        "nucleo-h743zi2",
    ] {
        let firmware = if board == "arduino-uno" {
            // UBRR0L must be explicitly programmed even at the reset divisor.
            [
                0xe000u16, 0x9300, 0xc4, // UBRR0L = 0
                0xe108, 0x9300, 0xc1, // RXEN | TXEN
                0x9100, 0xc0, 0xff07, 0xcffc, // poll RXC
                0x9110, 0xc6, 0x9310, 0xc6, // UDR0 loopback
                0xe400, 0x9300, 0xc0, // clear TXC
                0x3614, 0xf799, // cpi r17,'d'; brne poll
                0x9100, 0xc0, 0xff06, 0xcffc, // poll TXC
                0xe009, 0xbf03, 0x9588, // a reserved sleep mode halts
            ]
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect()
        } else {
            echo(board, Some(b'd'))
        };
        for mode in [
            &[][..],
            &["--steps", "1000000000000"],
            &["--vcd", "wave.vcd", "--vcd-signals", "uart0.*"],
        ] {
            if board != "pico" && !mode.is_empty() {
                continue;
            }
            eprintln!("{board} {mode:?}");
            let dir = ScratchDir::new("replay");
            fs::write(dir.join("echo.elf"), &firmware).unwrap();
            let mut args = vec!["--board", board];
            if board == "arduino-uno" {
                args.extend(["--load-addr", "0"]);
            } else {
                args.extend(["--fault-policy", "halt"]);
            }
            args.extend_from_slice(mode);
            let mut live = Run::start(
                &dir,
                &[
                    &args[..],
                    &[
                        "--uart",
                        endpoint,
                        "--speed",
                        speed,
                        "--uart",
                        "0=file:live.bin",
                        "--record-input",
                        "rec.toml",
                    ],
                ]
                .concat(),
            );
            let mut peer = open(&mut live, &dir);
            peer.write_all(b"ab").unwrap();
            thread::sleep(Duration::from_millis(2));
            peer.write_all(&[42; 530]).unwrap();
            thread::sleep(Duration::from_millis(5));
            peer.write_all(b"cd").unwrap();
            let state = live.finish(1);
            let tick = state
                .split_once("Tick: ")
                .unwrap()
                .1
                .lines()
                .next()
                .unwrap();
            assert_eq!(recording_hint(&state, "rec.toml"), tick);
            let data = fs::read(dir.join("live.bin")).unwrap();
            let sent = [b"ab".as_slice(), &[42; 530], b"cd"].concat();
            assert_uart(&dir, &sent, data.strip_prefix(b"!").unwrap_or(&data));
            let replay = Run::start(
                &dir,
                &[
                    &args[..],
                    &[
                        "--input",
                        "rec.toml",
                        "--timeout",
                        "1000000000000tick",
                        "--uart",
                        "0=file:replay.bin",
                    ],
                ]
                .concat(),
            )
            .finish(1);
            for log in [&state, &replay] {
                assert!(
                    log.contains("Halted: true") && log.contains("Tick: "),
                    "{log}"
                );
            }
            assert_uart(&dir, &data, &fs::read(dir.join("replay.bin")).unwrap());
            assert_eq!(
                state.split_once("--- Final State ---").unwrap().1,
                replay.split_once("--- Final State ---").unwrap().1
            );
        }
    }
}

fn assert_uart(dir: &ScratchDir, expected: &[u8], actual: &[u8]) {
    if expected == actual {
        return;
    }
    let offset = expected
        .iter()
        .zip(actual)
        .position(|(a, b)| a != b)
        .unwrap_or(expected.len().min(actual.len()));
    let start = offset.saturating_sub(12);
    let events = InputScript::from_toml(&fs::read_to_string(dir.join("rec.toml")).unwrap())
        .unwrap()
        .events
        .into_iter()
        .filter_map(|event| match event.action {
            Action::Uart { bytes, .. } => Some((event.at, bytes.len())),
            _ => None,
        })
        .collect::<Vec<_>>();
    panic!(
        "first difference at {offset}, window from {start}: expected (len {}) {:?}, actual (len {}) {:?}, UART (tick, len): {events:?}",
        expected.len(),
        &expected[start..expected.len().min(offset + 12)],
        actual.len(),
        &actual[start..actual.len().min(offset + 12)]
    );
}

fn pico() -> ScratchDir {
    let dir = ScratchDir::new("uart");
    fs::write(dir.join("echo.elf"), echo("pico", None)).unwrap();
    dir
}

fn late_input() -> ScratchDir {
    let dir = pico();
    fs::write(
        dir.join("in.toml"),
        "version = 1\n[[event]]\ntick = 150000\nuart = 0\ntext = 'z'\n",
    )
    .unwrap();
    dir
}

#[test]
fn warns_about_unreached_input() {
    let dir = late_input();
    for (cmd, extra, position, flag) in [
        ("run", &[][..], "800 us (100,000 tick)", "--timeout"),
        (
            "check",
            &[
                "--steps",
                "2000",
                "--uart",
                "0=file:out",
                "--expect-uart",
                "!",
            ],
            "16 us (2,000 tick)",
            "--steps",
        ),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mimop"))
            .current_dir(dir.path())
            .args([cmd, "echo.elf", "--input", "in.toml"])
            .args(extra)
            .output()
            .unwrap();
        let log = String::from_utf8(out.stderr).unwrap();
        assert!(out.status.success(), "{log}");
        assert!(
            log.contains(&format!(
                "warning: 1 input event(s) not reached: the run ended at {position}; raise {flag}"
            )),
            "{log}"
        );
    }
}

#[cfg(unix)]
#[test]
fn recording_hint_replays_late_input() {
    let dir = late_input();
    let log = Run::start(
        &dir,
        &[
            "--uart",
            "0=pty,nowait",
            "--uart",
            "0=file:live",
            "--input",
            "in.toml",
            "--record-input",
            "rec.toml",
            "--timeout",
            "200000tick",
        ],
    )
    .finish(0);
    let tick = recording_hint(&log, "rec.toml");
    assert_eq!(tick, "200000");
    Run::start(
        &dir,
        &[
            "--uart",
            "0=file:replay",
            "--input",
            "rec.toml",
            "--timeout",
            &format!("{tick}tick"),
        ],
    )
    .finish(0);
    let live = fs::read(dir.join("live")).unwrap();
    assert_eq!(live, b"!z");
    assert_eq!(fs::read(dir.join("replay")).unwrap(), live);
}

#[test]
fn file_keeps_check_output() {
    let dir = pico();
    let out = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .current_dir(dir.path())
        .args([
            "check",
            "echo.elf",
            "--uart",
            "0=file:out,nowait",
            "--expect-uart",
            "!",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(fs::read(dir.join("out,nowait")).unwrap(), b"!");
    #[cfg(target_os = "linux")]
    assert!(
        Run::start(&dir, &["--uart", "0=file:/dev/full"])
            .finish(2)
            .contains("/dev/full")
    );
}

#[test]
fn tcp_echo() {
    let dir = pico();
    let mut run = Run::start(
        &dir,
        &[
            "--uart",
            "0=tcp:0",
            "--speed",
            "max",
            "--record-input",
            "input.toml",
        ],
    );
    let addr = run.until("uart0: tcp ");
    assert!(addr.starts_with("127.0.0.1:"));
    run.until("uart0: waiting for a peer");
    let mut peer = connect(&addr);
    receive(&mut peer, b"!");
    let mut second = connect(&addr);
    assert_eq!(second.read(&mut [0]).unwrap(), 0);
    let all: Vec<_> = (0..=255).collect();
    peer.write_all(&all).unwrap();
    receive(&mut peer, &all);
    drop(peer);
    run.until("uart0: peer disconnected");
    let mut peer = connect(&addr);
    peer.write_all(b"again").unwrap();
    receive(&mut peer, b"again");
    #[cfg(unix)]
    {
        run.interrupt();
        run.finish(130);
        assert!(
            fs::read_to_string(dir.join("input.toml"))
                .unwrap()
                .contains("uart")
        );
    }
}

#[cfg(unix)]
fn slave(dir: &ScratchDir) -> fs::File {
    use std::os::unix::fs::OpenOptionsExt;
    fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32)
        .open(dir.join("peer"))
        .unwrap()
}

#[cfg(unix)]
fn receive_slave(file: &mut fs::File, expected: &[u8]) {
    assert_eq!(
        read_slave(file, |bytes| bytes.len() >= expected.len()),
        expected
    );
}

#[cfg(unix)]
fn read_slave(file: &mut fs::File, done: impl Fn(&[u8]) -> bool) -> Vec<u8> {
    let start = Instant::now();
    let mut bytes = vec![];
    while !done(&bytes) {
        assert!(start.elapsed() < DEADLINE);
        let mut buf = [0; 512];
        match file.read(&mut buf) {
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(5))
            }
            Ok(0) => panic!("unexpected EOF"),
            n => bytes.extend_from_slice(&buf[..n.unwrap()]),
        }
    }
    bytes
}

#[cfg(unix)]
#[test]
fn pty_echo() {
    use rustix::termios::{LocalModes, tcgetattr};
    let dir = pico();
    let path = dir.join("peer");
    fs::write(&path, b"keep").unwrap();
    let args = [
        "--uart",
        "0=pty:peer",
        "--speed",
        "max",
        "--record-input",
        "input.toml",
    ];
    assert!(Run::start(&dir, &args).finish(2).contains("peer"));
    assert_eq!(fs::read(&path).unwrap(), b"keep");
    fs::remove_file(&path).unwrap();
    std::os::unix::fs::symlink("missing", &path).unwrap();
    let mut run = Run::start(&dir, &args);
    assert!(run.until("uart0: pty ").ends_with(" (peer)"));
    run.until("uart0: waiting");
    let mut peer = slave(&dir);
    let attrs = tcgetattr(&peer).unwrap();
    assert!(
        !attrs
            .local_modes
            .intersects(LocalModes::ICANON | LocalModes::ECHO | LocalModes::ISIG)
    );
    receive_slave(&mut peer, b"!");
    let all: Vec<_> = (0..=255).collect();
    peer.write_all(&all).unwrap();
    receive_slave(&mut peer, &all);
    drop(peer);
    run.until("uart0: peer disconnected");
    // Like `printf short > peer`: closed before the emulator looks again.
    slave(&dir).write_all(b"short").unwrap();
    run.until("uart0: peer disconnected");
    let mut peer = slave(&dir);
    peer.write_all(b"again").unwrap();
    // The echo of "short" may still be on its way.
    read_slave(&mut peer, |bytes| bytes.ends_with(b"again"));
    run.interrupt();
    let log = run.finish(130);
    let tick = log
        .split_once("interrupted at tick ")
        .unwrap()
        .1
        .split_whitespace()
        .next()
        .unwrap();
    assert_eq!(recording_hint(&log, "input.toml"), tick);
    assert!(!path.is_symlink());
    assert_eq!(
        recorded_uart(&dir, "input.toml"),
        [&all[..], b"short", b"again"].concat()
    );
}

#[cfg(unix)]
fn recorded_uart(dir: &ScratchDir, name: &str) -> Vec<u8> {
    InputScript::from_toml(&fs::read_to_string(dir.join(name)).unwrap())
        .unwrap()
        .events
        .into_iter()
        .flat_map(|event| match event.action {
            Action::Uart { port: 0, bytes, .. } => bytes,
            action => panic!("{action:?}"),
        })
        .collect()
}

#[cfg(unix)]
#[test]
fn two_ports() {
    let dir = pico();
    let mut run = Run::start(
        &dir,
        &[
            "--uart",
            "0=tcp:0",
            "--uart",
            "1=pty:peer",
            "--speed",
            "max",
        ],
    );
    let mut tcp = connect(&run.until("uart0: tcp "));
    run.until("uart1: waiting");
    let mut pty = slave(&dir);
    tcp.write_all(b"zero").unwrap();
    pty.write_all(b"one").unwrap();
    receive(&mut tcp, b"!zero");
    receive_slave(&mut pty, b"!one");
}

#[cfg(unix)]
#[test]
fn waiting_and_nowait() {
    let dir = pico();
    let mut run = Run::start(&dir, &["--uart", "0=pty:peer", "--steps", "10"]);
    run.until("uart0: waiting");
    run.interrupt();
    assert!(run.finish(130).contains("interrupted at tick 0"));
    assert!(!dir.join("peer").is_symlink());
    let mut run = Run::start(&dir, &["--uart", "0=pty:peer"]);
    run.until("uart0: waiting");
    let start = Instant::now();
    let mut peer = slave(&dir);
    receive_slave(&mut peer, b"!");
    assert!(start.elapsed() >= Duration::from_millis(100));
    run.interrupt();
    run.finish(130);
    let log = Run::start(
        &dir,
        &[
            "--uart",
            "0=pty,nowait",
            "--timeout",
            "10000tick",
            "--speed",
            "max",
        ],
    )
    .finish(0);
    assert!(!log.contains("waiting") && !log.contains("Total slip") && log.contains("UART0 TX: 1"));
}

#[cfg(unix)]
#[test]
fn default_link_speed() {
    let dir = ScratchDir::new("speed");
    fs::write(
        dir.join("echo.elf"),
        arm::arm_elf_image(0x08000000, 0x20020000, &[0xbf30, 0xe7fe], &[]),
    )
    .unwrap();
    let start = Instant::now();
    let log = Run::start(
        &dir,
        &[
            "--board",
            "nucleo-f411re",
            "--uart",
            "0=pty,nowait",
            "--timeout",
            "4800000tick",
        ],
    )
    .finish(0);
    assert!(start.elapsed() >= Duration::from_millis(300) && log.contains("Total slip"));
}

#[cfg(unix)]
#[test]
fn unread_peer() {
    let dir = ScratchDir::new("unread");
    // Unconfigured PL011 uses immediate TX. Fill the slave queue without waiting for wire time.
    let firmware = arm::arm_elf_image(
        0x10000000,
        0x20004000,
        &[0x4803, 0x4904, 0x6301, 0x2121, 0x6001, 0xe7fd, 0, 0],
        &[0x40034000, 0x301],
    );
    fs::write(dir.join("echo.elf"), firmware).unwrap();
    let mut run = Run::start(
        &dir,
        &[
            "--uart",
            "0=pty:peer",
            "--steps",
            "100000",
            "--speed",
            "max",
        ],
    );
    run.until("uart0: waiting");
    let _peer = slave(&dir);
    let log = run.finish(0);
    let count = log
        .split_once("UART0 TX: ")
        .unwrap()
        .1
        .split_whitespace()
        .next()
        .unwrap()
        .parse::<usize>()
        .unwrap();
    assert!(count > 32768, "{log}");
    assert!(
        log.contains(&format!("uart0: {count} bytes dropped,")),
        "{log}"
    );
}

#[cfg(unix)]
#[test]
fn final_slice_only_drains_tx() {
    let dir = pico();
    let mut run = Run::start(
        &dir,
        &[
            "--uart",
            "0=pty:peer",
            "--uart",
            "0=file:last",
            "--uart",
            "1=pty:gate",
            "--record-input",
            "rec.toml",
            "--speed",
            "max",
            "--timeout",
            "125000tick",
        ],
    );
    run.until("uart0: waiting");
    let mut peer = slave(&dir);
    // Keep the board at tick zero until the entire input is queued.
    peer.write_all(b"later").unwrap();
    let _gate = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(dir.join("gate"))
        .unwrap();
    run.finish(0);
    assert_eq!(fs::read(dir.join("last")).unwrap(), b"!");
    assert!(
        !fs::read_to_string(dir.join("rec.toml"))
            .unwrap()
            .contains("uart")
    );
    Run::start(
        &dir,
        &["--uart", "0=pty:peer", "--uart", "0=file:missing/out"],
    )
    .finish(2);
    assert!(!dir.join("peer").is_symlink());
}

#[cfg(unix)]
#[test]
fn tcp_send_then_close() {
    let dir = pico();
    let mut run = Run::start(
        &dir,
        &[
            "--uart",
            "0=tcp:0",
            "--speed",
            "max",
            "--record-input",
            "e.toml",
        ],
    );
    let mut peer = connect(&run.until("uart0: tcp "));
    receive(&mut peer, b"!");
    let sent: Vec<_> = (0..20480).map(|i| (i % 251) as u8).collect();
    peer.write_all(&sent).unwrap();
    drop(peer);
    run.until("uart0: peer disconnected");
    run.interrupt();
    run.finish(130);
    let received = recorded_uart(&dir, "e.toml");
    assert_eq!(received.len(), sent.len());
    assert_eq!(received, sent);
}

#[cfg(target_os = "linux")]
#[test]
fn record_on_endpoint_error() {
    let dir = pico();
    let mut run = Run::start(
        &dir,
        &[
            "--uart",
            "0=tcp:0",
            "--uart",
            "1=file:/dev/full",
            "--record-input",
            "e.toml",
        ],
    );
    let _peer = connect(&run.until("uart0: tcp "));
    let log = run.finish(2);
    assert!(log.contains("/dev/full: No space left"), "{log}");
    assert!(recorded_uart(&dir, "e.toml").is_empty());
}

#[cfg(unix)]
#[test]
fn slow_emulation_warns_once() {
    let dir = pico();
    let mut run = Run::start(&dir, &["--speed", "1e9", "--uart", "0=pty,nowait"]);
    let warning = "warning: emulation is slower than --speed";
    run.until(warning);
    run.interrupt();
    assert_eq!(run.finish(130).matches(warning).count(), 1);
}

#[cfg(unix)]
#[test]
fn pty_restart_after_kill() {
    let dir = pico();
    let args = ["--uart", "0=pty:peer", "--speed", "max"];
    for _ in 0..5 {
        let mut first = Run::start(&dir, &args);
        first.until("uart0: waiting");
        first.child.kill().unwrap();
        first.child.wait().unwrap();
        let run = Run::start(&dir, &args);
        let line = std::iter::from_fn(|| run.lines.recv_timeout(DEADLINE).ok())
            .find(|line| line.starts_with("uart0: pty ") || line.starts_with("error:"))
            .unwrap();
        if line.contains("if no other run uses it") {
            // A parallel test can claim the old slave number.
            run.finish(2);
            fs::remove_file(dir.join("peer")).unwrap();
            continue;
        }
        assert!(line.starts_with("uart0: pty "), "{line}");
        let mut peer = slave(&dir);
        receive_slave(&mut peer, b"!");
        peer.write_all(b"x").unwrap();
        receive_slave(&mut peer, b"x");
        return;
    }
    panic!("slave number repeatedly claimed by another run");
}

#[cfg(target_os = "linux")]
#[test]
fn record_on_pty_session_error() {
    for steps in ["10000", "250000"] {
        let dir = pico();
        fs::write(
            dir.join("in.toml"),
            "version = 1\n[[event]]\ntick = 500\nuart = 0\ntext = 'z'\n",
        )
        .unwrap();
        let mut run = Run::start(
            &dir,
            &[
                "--uart",
                "0=pty:peer",
                "--uart",
                "1=file:/dev/full",
                "--input",
                "in.toml",
                "--record-input",
                "e.toml",
                "--steps",
                steps,
            ],
        );
        run.until("uart0: waiting");
        let _peer = slave(&dir);
        let log = run.finish(2);
        assert!(log.contains("/dev/full"), "{log}");
        assert!(recording_hint(&log, "e.toml").parse::<u64>().is_ok());
        assert_eq!(recorded_uart(&dir, "e.toml"), b"z");
    }
}

#[test]
fn duration_follows_hclk_in_every_execution_mode() {
    let dir = ScratchDir::new("cli-hclk");
    // Divide HCLK by two on the third instruction, then spin.
    for (board, cfgr, divider, expected) in [
        ("nucleo-f411re", 0x40023808, 0x80, 16002),
        ("nucleo-f446re", 0x40023808, 0x80, 16002),
        ("blue-pill", 0x40021004, 0x80, 8002),
        ("nucleo-g071rb", 0x40021008, 0x800, 16002),
        ("nucleo-l476rg", 0x40021008, 0x80, 4002),
    ] {
        let elf = arm::arm_elf_image(
            0x0800_0000,
            0x2000_4000,
            &[0x4901, 0x4802, 0x6008, 0xe7fe],
            &[cfgr, divider],
        );
        fs::write(dir.join("clock.elf"), elf).unwrap();
        for extra in [
            &[][..],
            &["--speed", "1"],
            &["--trace"],
            &["--vcd", "clock.vcd", "--vcd-signals", "gpio0.in"],
        ] {
            let out = Command::new(env!("CARGO_BIN_EXE_mimop"))
                .current_dir(dir.path())
                .args([
                    "run",
                    "clock.elf",
                    "--board",
                    board,
                    "--timeout",
                    "2ms",
                    "--verbose",
                ])
                .args(extra)
                .output()
                .unwrap();
            let log = String::from_utf8_lossy(&out.stderr);
            assert!(
                out.status.success() && log.contains(&format!("Tick: {expected}\n")),
                "{board} {extra:?} {}",
                log.lines().rev().take(20).collect::<Vec<_>>().join("\n")
            );
        }
    }
}

#[test]
fn shared_deadline_across_frontends() {
    let dir = ScratchDir::new("cli-time-frontends");
    let elf = arm::arm_elf_image(
        0x0800_0000,
        0x2000_4000,
        &[0x4901, 0x2080, 0x6008, 0xe7fe],
        &[0x40023808],
    );
    fs::write(dir.join("clock.elf"), elf).unwrap();
    fs::write(
        dir.join("wait.ts"),
        "export default async function(s){await s.sleep('1s');}",
    )
    .unwrap();
    fs::write(
        dir.join("events.toml"),
        "version=1\n[[event]]\nt='1ms'\ngpio=0\nlevel='high'\n",
    )
    .unwrap();
    for (cmd, opts, status, expected) in [
        (
            "check",
            &["clock.elf", "--verbose", "--expect-no-halt"][..],
            0,
            "Tick: 16002",
        ),
        (
            "run",
            &[
                "clock.elf",
                "--input",
                "events.toml",
                "--record-input",
                "log.toml",
                "--verbose",
            ],
            0,
            "Tick: 16002",
        ),
        #[cfg(feature = "scenario")]
        (
            "run",
            &["clock.elf", "--scenario", "wait.ts"],
            1,
            "tick 16002",
        ),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_mimop"))
            .current_dir(dir.path())
            .args([cmd, "--board", "nucleo-f411re", "--timeout", "2ms"])
            .args(opts)
            .output()
            .unwrap();
        let log = String::from_utf8_lossy(&out.stderr);
        assert!(
            out.status.code() == Some(status) && log.contains(expected),
            "{cmd} {opts:?} {log}"
        );
    }
    let events = fs::read_to_string(dir.join("log.toml")).unwrap();
    assert!(events.contains("tick = 8002"), "{events}");
}

#[test]
fn semihost_limits_use_virtual_time() {
    let dir = ScratchDir::new("cli-time-semi");
    fs::write(
        dir.join("loop.elf"),
        arm::arm_elf_image(0x20000000, 0x20004000, &[0xe7fe], &[]),
    )
    .unwrap();
    for cmd in [&["run", "--semihosting"][..], &["test-runner"]] {
        let out = Command::new(env!("CARGO_BIN_EXE_mimop"))
            .current_dir(dir.path())
            .args(cmd)
            .args(["--timeout", "200us", "loop.elf"])
            .output()
            .unwrap();
        let log = String::from_utf8_lossy(&out.stderr);
        assert!(
            out.status.code() == Some(124) && log.contains("200 us (25,000 tick)"),
            "{log}"
        );
    }
}

#[cfg(unix)]
#[test]
#[ignore = "requires loopback TCP and Embassy firmware"]
fn usb_tcp_echo() {
    let Ok(fw) = fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../soc/rp2040/tests/firmware-embassy/target/thumbv6m-none-eabi/release/usb_serial"
    )) else {
        return;
    };
    let dir = ScratchDir::new("usb");
    fs::write(dir.join("echo.elf"), fw).unwrap();
    let mut run = Run::start(
        &dir,
        &[
            "--usb",
            "tcp:0",
            "--speed",
            "max",
            "--record-input",
            "usb.jsonl",
        ],
    );
    let mut peer = connect(&run.until("usb: tcp "));
    peer.write_all(b"echo").unwrap();
    peer.set_read_timeout(Some(Duration::from_secs(120)))
        .unwrap();
    receive(&mut peer, b"echo");
    drop(peer);
    run.until("usb: peer disconnected");
    run.interrupt();
    run.finish(130);
    let events = InputScript::from_jsonl(&fs::read_to_string(dir.join("usb.jsonl")).unwrap())
        .unwrap()
        .events;
    assert!(events.iter().any(|e| matches!(
        e.action,
        Action::Usb(mimop::record::input::UsbInput::Dtr(false))
    )));
}

#[test]
fn usb_file_and_recording() {
    let dir = ScratchDir::new("usb-file");
    let elf = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../soc/rp2040/tests/firmware-embassy/target/thumbv6m-none-eabi/release/usb_serial"
    );
    if !std::path::Path::new(elf).exists() {
        return;
    }
    fs::write(
        dir.join("input.jsonl"),
        r#"{"tick":30000000,"usb":"serial","text":"usb"}"#,
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .current_dir(dir.path())
        .args([
            "check",
            elf,
            "--usb",
            "file:out",
            "--input",
            "input.jsonl",
            "--timeout",
            "55000000tick",
            "--expect-usb",
            "usb",
            "--expect-usb-contains",
            "sb",
            "--record-input",
            "record.jsonl",
            "--verbose",
        ])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(stderr.contains("USB: usb"), "{stderr}");
    assert_eq!(fs::read(dir.join("out")).unwrap(), b"usb");
    let record = fs::read_to_string(dir.join("record.jsonl")).unwrap();
    assert!(record.contains("\"dtr\":true"));
}

#[cfg(unix)]
#[test]
fn usb_pty_echo() {
    let Ok(fw) = fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../soc/rp2040/tests/firmware-embassy/target/thumbv6m-none-eabi/release/usb_serial"
    )) else {
        return;
    };
    let dir = ScratchDir::new("usb-pty");
    fs::write(dir.join("echo.elf"), fw).unwrap();
    let mut run = Run::start(
        &dir,
        &[
            "--usb",
            "pty:peer",
            "--speed",
            "max",
            "--record-input",
            "usb.jsonl",
        ],
    );
    run.until("usb: pty ");
    let mut peer = slave(&dir);
    peer.write_all(b"echo").unwrap();
    receive_slave(&mut peer, b"echo");
    drop(peer);
    run.until("usb: peer disconnected");
    // The message precedes the change of DTR. A second echo shows that it was applied.
    let mut peer = slave(&dir);
    peer.write_all(b"again").unwrap();
    receive_slave(&mut peer, b"again");
    run.interrupt();
    run.finish(130);
    let record = fs::read_to_string(dir.join("usb.jsonl")).unwrap();
    assert!(record.contains("\"dtr\":false"), "{record}");
}

#[test]
fn usb_board_connectors() {
    for (board, fixture, bin) in [
        ("nrf52840-dk", "firmware-embassy", "nrf-cdc"),
        ("xiao-nrf52840", "firmware-hal", "nrf-serial"),
    ] {
        let Some(elf) =
            mimop_testkit::firmware::build_nrf(env!("CARGO_MANIFEST_DIR"), fixture, bin)
        else {
            return;
        };
        check_usb_echo(board, &elf);
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    if root.join("third_party/ch32-hal/Cargo.toml").exists() {
        assert!(
            Command::new("sh")
                .arg(root.join("soc/ch32x035/tests/firmware/check.sh"))
                .output()
                .unwrap()
                .status
                .success()
        );
        check_usb_echo(
            "xiao-ch32x035",
            &fs::read(root.join("target/riscv32imc-unknown-none-elf/debug/usbd")).unwrap(),
        );
    }
}

fn check_usb_echo(board: &str, elf: &[u8]) {
    let dir = ScratchDir::new("usb-echo");
    fs::write(dir.join("serial.elf"), elf).unwrap();
    fs::write(
        dir.join("input.jsonl"),
        r#"{"tick":13000000,"usb":"serial","text":"USB"}"#,
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .current_dir(dir.path())
        .args([
            "check",
            "serial.elf",
            "--board",
            board,
            "--usb",
            "file:out",
            "--input",
            "input.jsonl",
            "--timeout",
            "15000000tick",
            "--expect-usb",
            "USB",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{board} {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(fs::read(dir.join("out")).unwrap(), b"USB");
}
