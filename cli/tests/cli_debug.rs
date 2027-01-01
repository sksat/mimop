use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::Command;

const FLASH: u32 = 0x0800_0000;
const CODE_OFFSET: u32 = 0x40;

/// Minimal little-endian ELF32 / EM_ARM executable with optional RAM segments.
fn debug_elf(load_addr: u32, extra: &[(u32, &[u8])]) -> Vec<u8> {
    let mut image = vec![0u8; CODE_OFFSET as usize];
    image[0..4].copy_from_slice(&0x2000_4000u32.to_le_bytes()); // SP
    image[4..8].copy_from_slice(&(load_addr + CODE_OFFSET + 1).to_le_bytes());
    image.extend_from_slice(&0x2001u16.to_le_bytes());
    image.extend_from_slice(&0x2102u16.to_le_bytes());
    image.extend_from_slice(&0xE7FEu16.to_le_bytes()); // b .

    const EHDR: u32 = 52;
    const PHDR: u32 = 32;
    let count = 1 + extra.len() as u32;
    let mut data_off = EHDR + PHDR * count;
    let mut elf = Vec::new();
    elf.extend_from_slice(&[0x7F, b'E', b'L', b'F', 1, 1, 1, 0]);
    elf.extend_from_slice(&[0; 8]);
    let h16 = |v: u16| v.to_le_bytes();
    let h32 = |v: u32| v.to_le_bytes();
    elf.extend_from_slice(&h16(2)); // ET_EXEC
    elf.extend_from_slice(&h16(40)); // EM_ARM
    elf.extend_from_slice(&h32(1)); // EV_CURRENT
    elf.extend_from_slice(&h32(load_addr + CODE_OFFSET + 1)); // e_entry
    elf.extend_from_slice(&h32(EHDR)); // e_phoff
    elf.extend_from_slice(&h32(0)); // e_shoff
    elf.extend_from_slice(&h32(0x0500_0200)); // e_flags (EABI5, soft float)
    elf.extend_from_slice(&h16(EHDR as u16));
    elf.extend_from_slice(&h16(PHDR as u16));
    elf.extend_from_slice(&h16(count as u16)); // e_phnum
    elf.extend_from_slice(&h16(40)); // e_shentsize
    elf.extend_from_slice(&h16(0)); // e_shnum
    elf.extend_from_slice(&h16(0)); // e_shstrndx
    assert_eq!(elf.len() as u32, EHDR);
    let segments = || std::iter::once((load_addr, image.as_slice())).chain(extra.iter().copied());
    for (load_addr, image) in segments() {
        elf.extend_from_slice(&h32(1)); // PT_LOAD
        elf.extend_from_slice(&h32(data_off));
        elf.extend_from_slice(&h32(load_addr)); // p_vaddr
        elf.extend_from_slice(&h32(load_addr)); // p_paddr
        elf.extend_from_slice(&h32(image.len() as u32)); // p_filesz
        elf.extend_from_slice(&h32(image.len() as u32)); // p_memsz
        elf.extend_from_slice(&h32(7)); // RWX
        elf.extend_from_slice(&h32(4));
        data_off += (image.len() as u32).next_multiple_of(4);
    }
    for (_, bytes) in segments() {
        elf.resize(elf.len().next_multiple_of(4), 0);
        elf.extend_from_slice(bytes);
    }
    elf
}

fn write_elf(load_addr: u32) -> (mimop_testkit::scratch::ScratchDir, PathBuf) {
    let dir = mimop_testkit::scratch::ScratchDir::new("cli-debug");
    let path = dir.join("loop.elf");
    std::fs::write(&path, debug_elf(load_addr, &[])).unwrap();
    (dir, path)
}
#[test]
fn rtt_capabilities() {
    for (board, addr) in [
        ("nucleo-h743zi2", FLASH),
        ("nucleo-h753zi", FLASH),
        ("nucleo-g071rb", FLASH),
        ("pico2", 0x20000100),
        ("xiao-rp2350", 0x20000100),
        ("arduino-uno", FLASH),
    ] {
        let (_dir, path) = write_elf(addr);
        let result = Command::new(env!("CARGO_BIN_EXE_mimop"))
            .arg("run")
            .arg(&path)
            .args(["--rtt", "--board", board, "--steps", "2"])
            .output()
            .unwrap();
        let log = String::from_utf8_lossy(&result.stderr);
        if board == "arduino-uno" {
            assert!(!result.status.success() && log.contains("--rtt"), "{log}");
        } else {
            assert!(result.status.success(), "{log}");
        }
    }
}

#[test]
fn rtt_output() {
    let message = b"hello rtt\n";
    for (board, code, ram) in [
        ("nucleo-h743zi2", FLASH, 0x3000_0000u32),
        ("nucleo-h753zi", FLASH, 0x3000_0000u32),
        ("nucleo-g071rb", FLASH, 0x2000_0000),
        ("pico2", 0x20000100, 0x20001000),
    ] {
        let mut block = vec![0; 16];
        block[..10].copy_from_slice(b"SEGGER RTT");
        // One up descriptor followed immediately by its ring, without a symbol hint.
        for word in [1, 0, 0, ram + 48, 32, message.len() as u32, 0, 0] {
            block.extend(word.to_le_bytes());
        }
        block.extend(message);
        block.resize(48 + 32, 0);
        let dir = mimop_testkit::scratch::ScratchDir::new("cli-rtt");
        let path = dir.join("rtt.elf");
        std::fs::write(&path, debug_elf(code, &[(ram, &block)])).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mimop"))
            .arg("run")
            .arg(path)
            .args(["--rtt", "--board", board, "--timeout", "10000tick"])
            .output()
            .unwrap();
        let log = String::from_utf8_lossy(&out.stderr);
        assert!(
            out.status.success() && log.contains("hello rtt\n"),
            "{board}: {log}"
        );
    }
}

const STM32_BOARDS: [&str; 7] = [
    "nucleo-h743zi2",
    "nucleo-h753zi",
    "nucleo-f411re",
    "nucleo-f446re",
    "nucleo-l476rg",
    "blue-pill",
    "nucleo-g071rb",
];
#[test]
fn stm32_gdb() {
    for board in STM32_BOARDS {
        check_gdb(board);
    }
}
#[test]
#[ignore = "requires localhost TCP"]
fn rp2350_gdb() {
    for board in ["pico2", "xiao-rp2350"] {
        check_gdb(board);
    }
}
fn decode_rsp(reply: &[u8]) -> String {
    let mut decoded = String::new();
    let mut bytes = reply.iter().copied();
    while let Some(b) = bytes.next() {
        if b == b'*' {
            let count = bytes.next().unwrap() - 29;
            decoded.extend(std::iter::repeat_n(
                decoded.chars().next_back().unwrap(),
                count as usize,
            ));
        } else {
            decoded.push(b as char);
        }
    }
    decoded
}
fn exercise_rsp(mut conn: std::net::TcpStream, board: &str) {
    use mimop_gdb::{ArmV6M, ArmV7EMFpu, ArmV7M, CortexMProfile};
    use std::io::{Read, Write};
    conn.set_read_timeout(Some(std::time::Duration::from_secs(5)))
        .unwrap();
    conn.set_nodelay(true).unwrap();
    let checksum = |s: &[u8]| s.iter().copied().fold(0u8, u8::wrapping_add);
    let mut packet = |request: &str| {
        let frame = format!("${request}#{:02x}", checksum(request.as_bytes()));
        conn.write_all(frame.as_bytes()).unwrap();
        let mut header = [0; 2];
        conn.read_exact(&mut header).unwrap();
        assert_eq!(&header, b"+$", "{board} {request}");
        let mut reply = Vec::new();
        loop {
            let mut byte = [0];
            conn.read_exact(&mut byte).unwrap();
            if byte[0] == b'#' {
                break;
            }
            reply.push(byte[0]);
        }
        let mut sum = [0; 2];
        conn.read_exact(&mut sum).unwrap();
        assert_eq!(sum, format!("{:02x}", checksum(&reply)).as_bytes());
        conn.write_all(b"+").unwrap();
        decode_rsp(&reply)
    };
    // CPUID at SCS offset 0xd00 in cpu/cortex-m/src/v7m/scs.rs
    // and cpu/cortex-m/src/v6m/scs.rs (G071).
    let rp = matches!(board, "pico2" | "xiao-rp2350");
    let (xml, cpuid) = match board {
        "pico2" | "xiao-rp2350" => (ArmV7EMFpu::xml(), 0x411f_d210),
        "nucleo-g071rb" => (ArmV6M::xml(), 0x410c_c601u32),
        "blue-pill" => (ArmV7M::xml(), 0x411f_c231),
        "nucleo-h743zi2" | "nucleo-h753zi" => (ArmV7EMFpu::xml(), 0x411f_c271),
        _ => (ArmV7EMFpu::xml(), 0x410f_c241),
    };
    let regs: Vec<_> = xml.split("<reg ").skip(1).collect();
    let hex_len: usize = regs
        .iter()
        .map(|r| {
            r.split_once("bitsize=\"")
                .unwrap()
                .1
                .split('"')
                .next()
                .unwrap()
                .parse::<usize>()
                .unwrap()
                / 4
        })
        .sum();
    let reg = |name: &str| {
        regs.iter()
            .position(|r| r.starts_with(&format!("name=\"{name}\"")))
            .unwrap()
    };
    packet("qSupported:swbreak+");
    let stop = packet("?");
    assert!(stop.starts_with(['T', 'S']), "{board} {stop}");
    if rp {
        assert_eq!(packet("Hg2"), "OK");
        assert_eq!(packet("P2=01020304"), "OK");
        assert_eq!(packet("p2"), "01020304");
        assert_eq!(packet("md0000000,4"), "01000000");
        assert_eq!(packet("Hg1"), "OK");
        assert_eq!(packet("md0000000,4"), "00000000");
    }
    assert_eq!(packet("g").len(), hex_len, "{board}");
    let pc = format!("p{:x}", reg("pc"));
    assert_eq!(
        packet(&pc),
        if rp { "40000010" } else { "40000008" },
        "{board}"
    );
    if xml == ArmV7EMFpu::xml() {
        assert_eq!(packet(&format!("p{:x}", reg("d0"))), "0000000000000000");
        assert_eq!(packet(&format!("p{:x}", reg("fpscr"))), "00000000");
    }
    assert_eq!(packet("P2=12345678"), "OK");
    assert_eq!(packet("p2"), "12345678");
    assert_eq!(packet("M20000000,4:abcdef01"), "OK");
    assert_eq!(packet("m20000000,4"), "abcdef01");
    assert_eq!(
        packet("me000ed00,4"),
        format!("{:08x}", cpuid.swap_bytes()),
        "{board}"
    );
    assert_eq!(
        packet(if rp { "Z0,10000044,2" } else { "Z0,08000044,2" }),
        "OK"
    );
    assert_eq!(packet("Hc1"), "OK");
    let stop = packet("c");
    assert!(
        stop.starts_with("T05") && stop.contains("swbreak:;"),
        "{board} {stop}"
    );
    assert_eq!(packet(&pc), if rp { "44000010" } else { "44000008" });
    assert_eq!(
        packet(if rp { "z0,10000044,2" } else { "z0,08000044,2" }),
        "OK"
    );
    // Rewind to MOVS because the breakpoint is on a self-branch.
    assert_eq!(packet(if rp { "Pf=42000010" } else { "Pf=42000008" }), "OK");
    assert_eq!(packet(&pc), if rp { "42000010" } else { "42000008" });
    let step = packet("s");
    assert!(step == "S05" || step.starts_with("T05"), "{step}");
    assert_eq!(packet(&pc), if rp { "44000010" } else { "44000008" });
    // RP2350 §3.7.4.11. Store then load through r1, with the watch
    // covering only the last byte of the word.
    assert_eq!(packet("M20000100,6:08600a68fee7"), "OK");
    assert_eq!(packet("P1=00000020"), "OK");
    for (kind, reply) in [(2, "watch:"), (3, "rwatch:"), (4, "awatch:")] {
        assert_eq!(packet("Pf=00010020"), "OK");
        assert_eq!(packet(&format!("Z{kind},20000003,1")), "OK");
        let stop = packet("c");
        assert!(stop.contains(reply), "{board} {stop}");
        assert_eq!(packet(&pc), if kind == 3 { "04010020" } else { "02010020" });
        assert_eq!(packet(&format!("z{kind},20000003,1")), "OK");
    }
    assert_eq!(packet("D"), "OK");
}

fn check_gdb(board: &str) {
    use std::{
        io::{BufRead, BufReader},
        net::TcpStream,
        process::Stdio,
    };
    let (_dir, path) = write_elf(if matches!(board, "pico2" | "xiao-rp2350") {
        0x10000000
    } else {
        FLASH
    });
    let mut server = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .arg("run")
        .arg(path)
        .args(["--board", board, "--gdb", "0", "--verbose"])
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(server.stderr.take().unwrap()).lines();
    let mut log = String::new();
    for line in lines.by_ref() {
        let line = line.unwrap();
        log.push_str(&line);
        if let Some(addr) = line.strip_prefix("Waiting for GDB connection on ") {
            let conn = TcpStream::connect(addr.trim_end_matches('.')).unwrap();
            exercise_rsp(conn, board);
            log.extend(lines.map(Result::unwrap));
            assert!(server.wait().unwrap().success(), "{log}");
            assert!(
                log.contains("GDB client disconnected.") && log.contains("--- Final State ---"),
                "{log}"
            );
            return;
        }
    }
    let status = server.wait().unwrap();
    panic!("server exited before listening ({status}): {log}");
}

#[test]
fn nordic_clients() {
    for board in ["nrf52840-dk", "nrf52840-dongle", "xiao-nrf52840"] {
        let (_dir, path) = write_elf(0);
        for tool in ["gdb-multiarch", "gdb", "lldb"] {
            if tool == "gdb"
                && !Command::new(tool)
                    .args(["-nx", "-batch", "-ex", "set architecture arm"])
                    .status()
                    .is_ok_and(|s| s.success())
            {
                continue;
            }
            debug_client(board, &path, tool);
        }
    }
}
fn debug_client(board: &str, path: &std::path::Path, tool: &str) {
    use std::{
        io::{BufRead, BufReader},
        process::Stdio,
    };
    if Command::new(tool).arg("--version").output().is_err()
        || std::net::TcpListener::bind("127.0.0.1:0").is_err()
    {
        return;
    }
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mimop"));
    cmd.arg("run")
        .arg(path)
        .args(["--board", board, "--gdb", "0"]);

    let mut child = cmd.stderr(Stdio::piped()).spawn().unwrap();
    let mut stderr = BufReader::new(child.stderr.take().unwrap());
    let addr = (&mut stderr)
        .lines()
        .map_while(Result::ok)
        .find_map(|l| {
            l.strip_prefix("Waiting for GDB connection on ")
                .map(|a| a.trim_end_matches('.').to_owned())
        })
        .expect("listener");
    let mut client = Command::new("timeout");
    client.args(["15", tool]);
    if tool == "lldb" {
        client.args([
            "-b",
            "-o",
            &format!("target create --arch thumbv7em {}", path.display()),
            "-o",
            &format!("gdb-remote {addr}"),
            "-o",
            "register read pc",
            "-o",
            "si",
            "-o",
            "detach",
        ]);
    } else {
        client.args(["-nx", "-batch"]).arg(path).args([
            "-ex",
            &format!("target remote {addr}"),
            "-ex",
            "info registers pc",
            "-ex",
            "si",
            "-ex",
            "detach",
        ]);
    }
    let r = client.output().unwrap();
    let _ = child.kill();
    let _ = child.wait();
    assert!(r.status.success(), "{r:?}");
}

const MB1364: [(&str, &str); 2] = [
    ("nucleo-h743zi2", "STM32H743ZITx"),
    ("nucleo-h753zi", "STM32H753ZITx"),
];

#[test]
fn mb1364_bmp() {
    for (board, chip) in MB1364 {
        check_bmp(
            board,
            &[
                &["info", "--verbose"],
                &["read", "--chip", chip, "b32", "0xe000ed00", "1"],
            ],
        );
    }
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "H7 sector erase can exceed the probe-rs timeout in debug builds"
)]
fn mb1364_bmp_download() {
    let dir = mimop_testkit::scratch::ScratchDir::new("mb1364-download");
    let image = dir.join("image.bin");
    let bytes: Vec<u8> = (0..3000u32).map(|i| (i * 7) as u8).collect();
    std::fs::write(&image, bytes).unwrap();
    for (board, chip) in MB1364 {
        #[rustfmt::skip]
        let download = [
            "download", "--chip", chip, "--verify", "--binary-format", "bin",
            "--base-address", "0x08020000", image.to_str().unwrap(),
        ];
        check_bmp(board, &[&download]);
    }
}

fn check_bmp(board: &str, commands: &[&[&str]]) {
    use std::{
        io::{BufRead, BufReader},
        process::Stdio,
    };
    if Command::new("probe-rs").arg("--version").output().is_err() {
        return;
    }
    let (_dir, path) = write_elf(FLASH);
    for &args in commands {
        let mut server = Command::new(env!("CARGO_BIN_EXE_mimop"))
            .arg("run")
            .arg(&path)
            .args(["--board", board, "--bmp", "0", "--verbose"])
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(server.stderr.take().unwrap())
            .lines()
            .map(Result::unwrap);
        let addr = lines
            .find_map(|l| {
                l.strip_prefix("BMP: waiting for connection on ")
                    .map(|s| s.trim_end_matches('.').to_owned())
            })
            .expect("BMP listener");
        let log = std::thread::spawn(move || lines.collect::<Vec<_>>().join("\n"));
        let output = Command::new("timeout")
            .args(["-k", "5", "30"])
            .arg("probe-rs")
            .args(args)
            .args(["--protocol", "swd"])
            .arg("--probe")
            .arg(format!("1d50:6018:{addr}"))
            .output()
            .unwrap();
        if !output.status.success() {
            let _ = server.kill();
        }
        let status = server.wait().unwrap();
        let log = log.join().unwrap();
        assert!(
            output.status.success() && status.success() && log.contains("--- Final State ---"),
            "{output:?} {log}"
        );
        let stdout = String::from_utf8_lossy(&output.stdout).to_lowercase();
        let expected = match args[0] {
            "info" => "ambaapb",
            "read" => "411fc271",
            // `--verify` compares the flash.
            _ => continue,
        };
        assert!(stdout.contains(expected), "{stdout}");
    }
}

#[path = "support/bmp.rs"]
mod bmp;
#[test]
fn h743_bmp_reconnect() {
    if Command::new("probe-rs").arg("--version").output().is_err() {
        return;
    }
    let (_dir, path) = write_elf(FLASH);
    let mut elf = debug_elf(FLASH, &[]);
    let start = elf.len() - 6;
    // adds r0, #1; str r0, [sp]; b back to adds
    elf[start..].copy_from_slice(&[1, 0x30, 0, 0x90, 0xfc, 0xe7]);
    std::fs::write(&path, elf).unwrap();
    let (_server, probe) = bmp::start(&path, "nucleo-h743zi2");
    let read = || {
        std::thread::sleep(std::time::Duration::from_millis(100));
        let out = Command::new("timeout")
            .args([
                "30",
                "probe-rs",
                "read",
                "--chip",
                "STM32H743ZITx",
                "b32",
                "0x20004000",
                "1",
                "--protocol",
                "swd",
                "--probe",
                &probe,
            ])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let s = String::from_utf8(out.stdout).unwrap();
        u32::from_str_radix(
            s.split_whitespace()
                .last()
                .unwrap()
                .trim_start_matches("0x"),
            16,
        )
        .unwrap()
    };
    let first = read();
    assert!(first > 0 && read() > first);
}

const STM32_FLASH: [(&str, &str); 5] = [
    ("nucleo-f411re", "STM32F411RETx"),
    ("nucleo-f446re", "STM32F446RETx"),
    ("blue-pill", "STM32F103C8Tx"),
    ("nucleo-g071rb", "STM32G071RBTx"),
    ("nucleo-l476rg", "STM32L476RGTx"),
];

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "flash operations can exceed the probe-rs timeout in debug builds"
)]
fn stm32_bmp_download() {
    let dir = mimop_testkit::scratch::ScratchDir::new("stm32-download");
    let image = dir.join("image.bin");
    // Force erase of the existing vectors and span multiple F1/G0/L4 pages.
    let mut bytes: Vec<u8> = (0..3000u32).map(|i| (i * 7) as u8).collect();
    bytes[..10].copy_from_slice(&[0, 16, 0, 32, 9, 0, 0, 8, 254, 231]);
    std::fs::write(&image, bytes).unwrap();
    for (board, chip) in STM32_FLASH {
        check_bmp(
            board,
            &[&[
                "download",
                "--chip",
                chip,
                "--verify",
                "--binary-format",
                "bin",
                "--base-address",
                "0x08000000",
                image.to_str().unwrap(),
            ]],
        );
    }
}

// Relink the portable Thumb-1 logger for the smallest STM32 memory map.
fn stm32_logger() -> (mimop_testkit::scratch::ScratchDir, PathBuf) {
    debug_logger(FLASH)
}
fn debug_logger(base: u32) -> (mimop_testkit::scratch::ScratchDir, PathBuf) {
    let dir = mimop_testkit::scratch::ScratchDir::new("debug-defmt");
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../soc/rp2040/tests/firmware-defmt");
    for file in [
        "Cargo.lock",
        "Cargo.toml",
        ".cargo/config.toml",
        "src/defmt_hello.rs",
    ] {
        let dest = dir.join(file);
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        std::fs::copy(fixture.join(file), dest).unwrap();
    }
    std::fs::write(
        dir.join("memory.x"),
        "MEMORY {
        FLASH : ORIGIN = 0x08000000, LENGTH = 64K
        RAM : ORIGIN = 0x20000000, LENGTH = 20K
    }"
        .replace("0x08000000", &format!("{base:#x}")),
    )
    .unwrap();
    let status = Command::new(env!("CARGO"))
        .current_dir(dir.path())
        .env("CARGO_TARGET_DIR", dir.join("target"))
        .args(["build", "-j3", "--locked", "--bin", "defmt_hello"])
        .status()
        .unwrap();
    assert!(status.success());
    let path = dir.join("target/thumbv6m-none-eabi/debug/defmt_hello");
    (dir, path)
}

#[test]
#[ignore = "requires the thumbv6m firmware toolchain and cached defmt dependencies"]
fn stm32_logger_boot() {
    let (_workspace, path) = stm32_logger();
    for (board, _) in STM32_FLASH {
        let out = Command::new(env!("CARGO_BIN_EXE_mimop"))
            .arg("run")
            .arg(&path)
            .args(["--board", board, "--rtt", "--timeout", "100000tick"])
            .output()
            .unwrap();
        assert!(
            out.status.success() && String::from_utf8_lossy(&out.stderr).contains("Hello defmt!"),
            "{board} {out:?}"
        );
    }
}

#[test]
#[ignore = "requires TCP, probe-rs 0.32 and the thumbv6m firmware toolchain"]
fn stm32_bmp_defmt() {
    let (_workspace, path) = stm32_logger();
    for (board, chip) in STM32_FLASH {
        let (_dir, boot) = write_elf(FLASH);
        let (_server, probe) = bmp::start(&boot, board);
        let mut run = Command::new("timeout")
            .args(["-k", "3", "30", "probe-rs", "run", "--chip", chip])
            .args(["--protocol", "swd", "--probe", &probe])
            .arg(&path)
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let found = BufReader::new(run.stdout.take().unwrap())
            .lines()
            .map_while(Result::ok)
            .any(|line| line.contains("Hello defmt!"));
        // `probe-rs run` does not exit by itself; `timeout` forwards SIGTERM to it.
        let _ = Command::new("kill").arg(run.id().to_string()).status();
        run.wait().unwrap();
        assert!(found, "{board}");
    }
}

#[test]
#[ignore = "requires localhost TCP, probe-rs 0.32 and cached thumbv6m defmt toolchain"]
fn stock_rp_probes() {
    let (_workspace, path) = debug_logger(0x10000000);
    for (board, chip) in [("pico", "RP2040"), ("pico2", "RP235x")] {
        let (_dir, boot) = write_elf(0x10000000);
        for args in [
            &["download", "--verify"][..],
            &["reset"],
            &["read", "--core", "0", "b32", "0xd0000000", "1"],
            &["read", "--core", "1", "b32", "0xd0000000", "1"],
            &["run"],
            &["attach"],
        ] {
            let log = matches!(args[0], "run" | "attach");
            let (_server, probe) =
                bmp::start_transport(if args[0] == "attach" { &path } else { &boot }, board, true);
            let mut cmd = Command::new("timeout");
            cmd.args(["-k", "2", "15", "probe-rs"])
                .args(args)
                .args(["--chip", chip, "--probe", &probe]);
            if log || args[0] == "download" {
                cmd.arg(&path);
            }
            let out = cmd.output().unwrap();
            let stdout = String::from_utf8_lossy(&out.stdout);
            assert!(
                if log {
                    stdout.contains("Hello defmt!")
                } else {
                    out.status.success()
                },
                "{board} {args:?} {out:?}"
            );
            if args[0] == "read" {
                assert!(stdout.contains(&format!("0000000{}", args[2])), "{stdout}");
            }
        }
    }
}

#[test]
#[ignore = "requires localhost TCP, util-linux script, probe-rs 0.32 and cached thumbv6m defmt toolchain"]
fn stock_rp_breakpoints() {
    use object::{Object, ObjectSymbol};
    use std::io::Write;
    use std::process::Stdio;
    let (_workspace, path) = debug_logger(0x10000000);
    let bytes = std::fs::read(&path).unwrap();
    let file = object::File::parse(bytes.as_slice()).unwrap();
    let pc = file.symbol_by_name("main").unwrap().address() & !1;
    for (board, chip) in [("pico", "RP2040"), ("pico2", "RP235x")] {
        let (_server, probe) = bmp::start_transport(&path, board, true);
        // The interactive debugger opens /dev/tty even with redirected stdin.
        let mut client = Command::new("timeout")
            .args([
                "-k",
                "2",
                "15",
                "script",
                "-qec",
                r#"probe-rs debug --chip "$CHIP" --probe "$PROBE" "$ELF""#,
                "/dev/null",
            ])
            .env("CHIP", chip)
            .env("PROBE", probe)
            .env("ELF", &path)
            .env("TERM", "dumb")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_secs(1));
        for cmd in ["reset", &format!("break *{pc:#x}"), "c", "info reg", "quit"] {
            write!(client.stdin.as_mut().unwrap(), "{cmd}\r").unwrap();
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        let out = client.wait_with_output().unwrap();
        let log = String::from_utf8_lossy(&out.stdout);
        assert!(
            log.lines()
                .any(|l| l.contains("R15/PC") && l.contains(&format!("{pc:#x}"))),
            "{board}: {log}"
        );
    }
}

#[test]
fn rp2350_gdb_in_memory() {
    use mimop_rp2350::system::{Rp2350System, debug::Target};
    let mut sys = Rp2350System::new();
    sys.load_elf(&debug_elf(0x10000000, &[])).unwrap();
    let log = rsp(
        Target::new(sys, u64::MAX),
        &[
            "qSupported:swbreak+",
            "?",
            "Hg2",
            "P2=12345678",
            "p2",
            "md0000000,4",
            "Hg1",
            "M20000000,4:abcdef01",
            "m20000000,4",
            "Z0,10000044,2",
            "Hc1",
            "c",
            "pf",
            "z0,10000044,2",
            "M20000100,6:08600a68fee7",
            "P1=00000020",
            "Pf=00010020",
            "Z2,20000003,1",
            "c",
            "z2,20000003,1",
            "Z3,20000000,4",
            "c",
            "z3,20000000,4",
            "Pf=40000010",
            "s",
            "pf",
            "D",
        ],
    );
    for reply in [
        "$12345678#",
        "$01000000#",
        "$abcdef01#",
        "swbreak:;",
        "$44000010#",
        "$42000010#",
        "watch:20000003",
        "rwatch:20000000",
    ] {
        assert!(log.contains(reply), "missing {reply} in {log}");
    }
}

fn probe_032() -> bool {
    Command::new("probe-rs")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.stdout.starts_with(b"probe-rs 0.32."))
}
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "flash operations can exceed the probe-rs timeout in debug builds"
)]
fn stock_nordic_probes() {
    if !probe_032() || std::net::TcpListener::bind("127.0.0.1:0").is_err() {
        return;
    }
    let (_workspace, path) = debug_logger(0);
    for (board, chip) in [
        ("nrf52840-dk", "nRF52840_xxAA"),
        ("nrf52840-dongle", "nRF52840_xxAA"),
        ("xiao-nrf52840", "nRF52840_xxAA"),
    ] {
        let (_dir, boot) = write_elf(0);
        for args in [
            &["download", "--verify"][..],
            &["reset"],
            &["run"],
            &["attach"],
        ] {
            let log = matches!(args[0], "run" | "attach");
            let (_server, probe) =
                bmp::start_transport(if args[0] == "attach" { &path } else { &boot }, board, true);
            let mut cmd = Command::new("timeout");
            cmd.args(["-k", "2", "15", "probe-rs"])
                .args(args)
                .args(["--chip", chip, "--probe", &probe]);
            if log || args[0] == "download" {
                cmd.arg(&path);
            }
            let out = cmd.output().unwrap();
            let stdout = String::from_utf8_lossy(&out.stdout);
            assert!(
                if log {
                    stdout.contains("Hello defmt!")
                } else {
                    out.status.success()
                },
                "{board} {args:?} {out:?}"
            );
        }
    }
}

// RV32I §2.1, §2.8 and C §16.4. EBREAK stops before retirement.
#[test]
fn rv_debug_contract() {
    use mimop::debug::{DebugTarget, StopReason};
    use mimop_gdb::{QingKe, Session};
    let mut t = Session::<_, QingKe>::new(mimop_ch32x035::System::default());
    assert_eq!(t.write_memory(0, &[0x93, 0, 0x10, 0, 2, 0x90]), 6);
    assert!(t.write_register(0, 0, 7));
    assert_eq!(t.read_register(0, 0), Some(0));
    assert_eq!(t.single_step(0), StopReason::SingleStep);
    assert_eq!(t.read_register(0, 1), Some(1));
    assert_eq!(t.single_step(0), StopReason::Breakpoint(4));
}

fn rsp<T: mimop_gdb::GdbDebuggee>(sys: T, cmds: &[&str]) -> String {
    use gdbstub::{
        conn::{Connection, ConnectionExt},
        stub::GdbStub,
    };

    struct Wire<'a> {
        input: std::vec::IntoIter<u8>,
        output: &'a mut Vec<u8>,
    }
    impl Connection for Wire<'_> {
        type Error = std::io::Error;
        fn write(&mut self, b: u8) -> std::io::Result<()> {
            self.output.push(b);
            Ok(())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    impl ConnectionExt for Wire<'_> {
        fn read(&mut self) -> std::io::Result<u8> {
            self.input
                .next()
                .ok_or(std::io::ErrorKind::UnexpectedEof.into())
        }
        fn peek(&mut self) -> std::io::Result<Option<u8>> {
            Ok(self.input.as_slice().first().copied())
        }
    }
    let mut target = mimop_gdb::GdbTarget::new(sys);
    let mut input = vec![];
    for cmd in cmds {
        let sum = cmd.bytes().fold(0, u8::wrapping_add);
        input.extend(format!("+${cmd}#{sum:02x}").bytes());
    }
    let mut output = vec![];
    let wire = Wire {
        input: input.into_iter(),
        output: &mut output,
    };
    GdbStub::new(wire)
        .run_blocking::<mimop_gdb::EventLoop<_, _>>(&mut target)
        .unwrap();
    decode_rsp(&output)
}
#[test]
fn rv_packets() {
    use mimop_gdb::{Hazard3, QingKe, Session};
    use mimop_rp2350::system::{Arch, ArchSel, Rp2350System};
    let m = Rp2350System::with_arch(ArchSel {
        core0: Arch::RiscV,
        core1: Arch::RiscV,
    });
    let l = rsp(
        Session::<_, Hazard3>::new(m),
        &["?", "Hg2", "P1=11111111", "p1", "Hg1", "p1", "D"],
    );
    assert!(l.contains("$11111111#") && l.contains("$00000000#"), "{l}");
    let l = rsp(
        Session::<_, QingKe>::new(mimop_ch32x035::System::default()),
        &[
            "?",
            "M0,6:23a000000290",
            "P1=00000020",
            "Z2,20000000,4",
            "c",
            "p20",
            "D",
        ],
    );
    assert!(l.contains("watch:") && l.contains("$04000000#"), "{l}");
}

// CH32X035 RM §§2, 23. Use the physical USR range selected by ch32-x0-usr.
#[test]
fn ch32x035_bmp_download() {
    if !probe_032() {
        return;
    }
    let (dir, path) = write_elf(0);
    let mut elf = debug_elf(0, &[]);
    elf[18..20].copy_from_slice(&243u16.to_le_bytes());
    elf[24..28].copy_from_slice(&0u32.to_le_bytes());
    let start = elf.len() - (CODE_OFFSET as usize + 6);
    elf[start..start + 4].copy_from_slice(&0x6fu32.to_le_bytes());
    std::fs::write(&path, elf).unwrap();
    let image = dir.join("replacement.bin");
    let mut bytes = [0x5a; 512];
    bytes[..4].copy_from_slice(&0x6fu32.to_le_bytes());
    std::fs::write(&image, bytes).unwrap();
    let (_server, probe) = bmp::start(&path, "xiao-ch32x035");
    let result = Command::new("timeout")
        .args([
            "60",
            "probe-rs",
            "download",
            "--verify",
            "--probe",
            &probe,
            "--protocol",
            "jtag",
            "--chip",
            "CH32X035G8U6",
            "--binary-format",
            "bin",
            "--base-address",
            "0x08000000",
        ])
        .arg(image)
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
}

#[test]
fn rv_clients() {
    for (board, base) in [("pico2", 0x10000000), ("xiao-ch32x035", 0)] {
        let (_dir, path) = write_elf(base);
        let mut elf = debug_elf(base, &[]);
        elf[18..20].copy_from_slice(&243u16.to_le_bytes());
        elf[24..28].copy_from_slice(&(base + CODE_OFFSET).to_le_bytes());
        // RP2350 §5.9.5: an image without ENTRY_POINT starts at its lowest
        // address, so the Arm vector table has to become code as well.
        let code = elf.len() - (CODE_OFFSET as usize + 6);
        let (nops, end) = elf[code..].split_at_mut(CODE_OFFSET as usize + 4);
        nops.as_chunks_mut::<2>().0.fill([1, 0]);
        end.copy_from_slice(&[1, 0xa0]);
        std::fs::write(&path, elf).unwrap();
        for tool in [
            "gdb-multiarch",
            "riscv64-unknown-elf-gdb",
            "riscv-none-elf-gdb",
        ] {
            debug_client(board, &path, tool)
        }
        if probe_032() && std::net::TcpListener::bind("127.0.0.1:0").is_ok() {
            let rp = board == "pico2";
            let (_server, probe) = bmp::start_transport(&path, board, rp);
            let out = Command::new("timeout")
                .args([
                    "20",
                    "probe-rs",
                    "read",
                    "--probe",
                    &probe,
                    "--chip",
                    if rp { "RP235x_riscv" } else { "CH32X035G8U6" },
                    "--protocol",
                    if rp { "swd" } else { "jtag" },
                    "b32",
                    &format!("{:#x}", base + CODE_OFFSET),
                    "1",
                ])
                .output()
                .unwrap();
            assert!(
                out.status.success() && String::from_utf8_lossy(&out.stdout).contains("00010001"),
                "{out:?}"
            );
        }
    }
}

// ATmega328P datasheet, AVR CPU and Memories. AVR instruction set manual, BREAK.
// GDB avr-tdep uses byte PCs and a 39-byte register packet.
#[test]
fn avr_packets() {
    use mimop_atmega328p::system::Atmega328pSystem;
    use mimop_gdb::{Avr, Session};
    let log = rsp(
        Session::<_, Avr>::new(Atmega328pSystem::new()),
        &[
            "?",
            "M0,4:01e09895",
            "M800100,1:ca",
            "M810000,1:fe",
            "m800100,1",
            "m810000,1",
            "s",
            "p10",
            "p22",
            "c",
            "D",
        ],
    );
    for reply in ["$ca#", "$fe#", "$01#", "$02000000#"] {
        assert!(log.contains(reply), "{log}")
    }
}
// ATmega328P §8.3. LDS and STS use the data space, independent of the flash PC.
#[test]
fn avr_data_watchpoints() {
    use mimop_atmega328p::system::Atmega328pSystem;
    use mimop_gdb::{Avr, Session};
    for (packet, reason, pc) in [
        ("Z2,800100,1", "watch:", "$04000000#"),
        ("Z3,800100,1", "rwatch:", "$08000000#"),
        ("Z4,800100,1", "awatch:", "$04000000#"),
    ] {
        let log = rsp(
            Session::<_, Avr>::new(Atmega328pSystem::new()),
            &["?", "M0,a:00930001109100019895", packet, "c", "p22", "D"],
        );
        assert!(log.contains(reason) && log.contains(pc), "{log}");
    }
}
#[test]
fn avr_client() {
    if Command::new("avr-gdb").arg("--version").output().is_err() {
        return;
    }
    if let Some(elf) = mimop_testkit::firmware::build_avr_asm(
        concat!(env!("CARGO_MANIFEST_DIR"), "/../soc/atmega328p"),
        "blink",
    ) {
        let (_dir, path) = write_elf(0);
        std::fs::write(&path, elf).unwrap();
        debug_client("arduino-uno", &path, "avr-gdb");
    }
}

// Nordic PS v4.0 NVMC. Run the installed probe-rs 0.32 algorithm from RAM.
#[test]
fn nordic_flash_algorithm() {
    use mimop::debug::{DebugTarget, StopReason};
    use mimop::time::Tick;
    use std::io::Write;
    use std::process::Stdio;
    let Some(home) = std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cargo")))
    else {
        return;
    };
    let Some(yaml) = std::fs::read_dir(home.join("registry/src"))
        .into_iter()
        .flatten()
        .flatten()
        .find_map(|e| {
            std::fs::read_to_string(e.path().join("probe-rs-0.32.0/targets/nRF52_Series.yaml")).ok()
        })
    else {
        return;
    };
    let data = yaml
        .lines()
        .find_map(|l| l.strip_prefix("  instructions: "))
        .unwrap();
    let Ok(mut cmd) = Command::new("base64")
        .arg("-d")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
    else {
        return;
    };
    cmd.stdin
        .take()
        .unwrap()
        .write_all(data.as_bytes())
        .unwrap();
    let out = cmd.wait_with_output().unwrap();
    assert!(out.status.success());
    let mut t = mimop_nrf52840::System::default();
    let base = 0x20000000;
    assert_eq!(t.write_memory(base, &out.stdout), out.stdout.len());
    t.write_memory(base + 4096, &[1, 2, 3, 4]);
    for (r, v) in [
        (0, 0),
        (1, 4),
        (2, base + 4096),
        (13, base + 8192),
        (14, base + 1),
        (15, base + 0x70),
    ] {
        assert!(t.write_register(0, r, v))
    }
    assert_eq!(t.run_until_stop(Tick(10000)), StopReason::Breakpoint(base));
    let mut b = [0; 4];
    assert_eq!(t.read_memory(0, &mut b), 4);
    assert_eq!(b, [1, 2, 3, 4]);
    t.write_register(0, 0, 0);
    t.write_register(0, 14, base + 1);
    t.write_register(0, 15, base + 0x48);
    t.resume(0);
    assert_eq!(
        t.run_until_stop(Tick(6_000_000)),
        StopReason::Breakpoint(base)
    );
    assert_eq!(t.read_memory(0, &mut b), 4);
    assert_eq!(b, [255; 4]);
}

// IHI 0031 ADIv5 AP selection and nRF52840 PS 4.0 CTRL-AP.
#[test]
fn nordic_packets() {
    let mut t = mimop_nrf52840::System::default();
    t.boot();
    let l = rsp(
        t,
        &[
            "?",
            "P0=23010000",
            "p0",
            "M20000000,2:abcd",
            "m20000000,2",
            "D",
        ],
    );
    assert!(l.contains("$23010000#") && l.contains("$abcd#"), "{l}");
    let mut s = mimop_bmp::BmpServer::new(
        mimop_nrf52840::Target::new(mimop_nrf52840::System::default()),
        &[][..],
        vec![],
    );
    assert_eq!(s.handle_command(b"Ha000100fc"), b"02880000");
    assert_eq!(s.handle_command(b"Ha0001000c"), b"00000001");
    // COBS stream on Glasgow endpoint 1. SELECT AP1, posted read, then RDBUFF.
    let input = [3, 1, 8, 1, 1, 4, 1, 15, 14, 0];
    let mut out = vec![];
    mimop_bmp::BmpServer::new(
        mimop_nrf52840::Target::new(mimop_nrf52840::System::default()),
        &input[..],
        &mut out,
    )
    .run_glasgow()
    .unwrap();
    assert_eq!(out, [4, 1, 17, 1, 1, 1, 1, 3, 1, 1, 1, 1, 1, 0]);
}

// RV32I §2.5 and AVR Instruction Set Manual RJMP. The debugger has no
// architectural work to do between branches when no breakpoint matches.
#[test]
fn idle_sessions() {
    use mimop::{
        debug::{DebugMachine, DebugTarget, StopReason},
        time::Tick,
    };
    use mimop_gdb::{Avr, Hazard3, QingKe, Session};
    use mimop_rp2350::system::{Arch, ArchSel, Rp2350System};
    let end = Tick(240);
    let mut a = mimop_atmega328p::system::Atmega328pSystem::new();
    let mut b = Session::<_, Avr>::new(mimop_atmega328p::system::Atmega328pSystem::new());
    a.load_flash(0, &[255, 207]);
    b.write_memory(0, &[255, 207]);
    a.run_until(end);
    assert_eq!(b.run_until_stop(end), StopReason::HaltRequest);
    assert_eq!(
        (a.current_tick, a.cpu.pc),
        (b.current_tick(), b.machine.cpu.pc)
    );
    let mut a = mimop_ch32x035::System::default();
    a.patch(0, &[0x6f, 0, 0, 0]);
    let mut b = Session::<_, QingKe>::new(a.clone());
    a.run_until(end.0).unwrap();
    assert_eq!(b.run_until_stop(end), StopReason::HaltRequest);
    assert_eq!(a, b.machine);
    let make = || {
        let mut m = Rp2350System::with_arch(ArchSel {
            core0: Arch::RiscV,
            core1: Arch::RiscV,
        });
        assert!(m.put(0, 32, 0x20000000));
        assert_eq!(m.patch(0x20000000, &[0x6f, 0, 0, 0]), 4);
        m
    };
    let mut a = make();
    let mut b = Session::<_, Hazard3>::new(make());
    a.run_until(end);
    assert_eq!(b.run_until_stop(end), StopReason::HaltRequest);
    assert!(!a.is_halted());
    assert_eq!(a.current_tick(), b.current_tick());
    for r in [32, 0xb00, 0xb02] {
        assert_eq!(a.reg(0, r), b.read_register(0, r))
    }
}

#[test]
fn rv_hardware_stop() {
    let l = rsp(
        mimop_gdb::Session::<_, mimop_gdb::QingKe>::new(mimop_ch32x035::System::default()),
        &[
            "qSupported:hwbreak+",
            "?",
            "M0,6:010001000290",
            "Z1,2,2",
            "c",
            "p20",
            "z1,2,2",
            "D",
        ],
    );
    assert!(l.contains("hwbreak:") && l.contains("$02000000#"), "{l}");
}

// GDB's pipe transport exercises target-description negotiation without a listener.
#[test]
fn gdb_pipe() {
    use mimop_gdb::{Avr, Hazard3, QingKe, Session};
    use mimop_rp2350::system::{Arch, ArchSel, Rp2350System};
    fn serve<T: mimop_gdb::GdbDebuggee>(mut sys: T, pc: u16, a: u32, code: &[u8]) {
        use std::io::{Read, Write};
        struct Pipe;
        impl gdbstub::conn::Connection for Pipe {
            type Error = std::io::Error;
            fn write(&mut self, b: u8) -> std::io::Result<()> {
                std::io::stdout().write_all(&[b])
            }
            fn flush(&mut self) -> std::io::Result<()> {
                std::io::stdout().flush()
            }
        }
        impl gdbstub::conn::ConnectionExt for Pipe {
            fn read(&mut self) -> std::io::Result<u8> {
                let mut b = [0];
                std::io::stdin().read_exact(&mut b)?;
                Ok(b[0])
            }
            fn peek(&mut self) -> std::io::Result<Option<u8>> {
                Ok(None)
            }
        }
        assert_eq!(sys.write_memory(a, code), code.len());
        assert!(sys.write_register(0, pc, a));
        gdbstub::stub::GdbStub::new(Pipe)
            .run_blocking::<mimop_gdb::EventLoop<_, _>>(&mut mimop_gdb::GdbTarget::new(sys))
            .unwrap();
    }
    if let Ok(m) = std::env::var("MIMOP_GDB_PIPE") {
        return match m.as_str() {
            "avr" => serve(
                Session::<_, Avr>::new(mimop_atmega328p::system::Atmega328pSystem::new()),
                34,
                0,
                &[1, 224, 0x98, 0x95],
            ),
            "m33" => serve(
                mimop_rp2350::system::debug::Target::new(Rp2350System::new(), u64::MAX),
                15,
                0x20000000,
                &[1, 32, 1, 0x49, 8, 0x60, 0, 0xbe, 0, 1, 0, 0x20],
            ),
            "nrf" => serve(mimop_nrf52840::System::default(), 15, 0, &[1, 32, 0, 190]),
            "rp" => serve(
                Session::<_, Hazard3>::new(Rp2350System::with_arch(ArchSel {
                    core0: Arch::RiscV,
                    core1: Arch::RiscV,
                })),
                32,
                0x20000000,
                &[0x93, 0, 0x10, 0, 2, 0x90],
            ),
            _ => serve(
                Session::<_, QingKe>::new(mimop_ch32x035::System::default()),
                32,
                0,
                &[0x93, 0, 0x10, 0, 2, 0x90],
            ),
        };
    }
    for (m, arch, reg) in [
        ("m33", "arm", "r0"),
        ("nrf", "arm", "r0"),
        ("rp", "riscv:rv32", "ra"),
        ("ch", "riscv:rv32", "ra"),
        ("avr", "avr:5", "r16"),
    ] {
        let tool = if m == "avr" && Command::new("avr-gdb").arg("--version").output().is_ok() {
            "avr-gdb"
        } else {
            "gdb"
        };
        if !Command::new(tool)
            .args(["-nx", "-batch", "-ex", &format!("set architecture {arch}")])
            .output()
            .is_ok_and(|o| o.status.success())
        {
            continue;
        }
        let exe = std::env::current_exe().unwrap();
        let o = Command::new("timeout")
            .env("MIMOP_GDB_PIPE", m)
            .args([
                "12",
                tool,
                "-nx",
                "-batch",
                "-ex",
                &format!("set architecture {arch}"),
                "-ex",
                &format!(
                    "target remote | '{}' --exact gdb_pipe --nocapture",
                    exe.display()
                ),
            ])
            .args(if m == "m33" {
                &["-ex", "watch *(unsigned int*)0x20000100", "-ex", "continue"][..]
            } else {
                &["-ex", "stepi"][..]
            })
            .args([
                "-ex",
                &format!("printf \"RESULT=%d\\n\", ${reg}"),
                "-ex",
                "detach",
            ])
            .output()
            .unwrap();
        assert!(
            o.status.success()
                && !String::from_utf8_lossy(&o.stderr).contains("Target-supplied registers")
                && String::from_utf8_lossy(&o.stdout).contains("RESULT=1"),
            "{m}: {o:?}"
        );
        if m == "m33" {
            let out = String::from_utf8_lossy(&o.stdout);
            assert!(
                out.contains("Hardware watchpoint") && out.contains("New value = 1"),
                "{out}"
            );
        }
    }
}

// nRF52840 PS §4.8. The RSP server programs the same DWT as MEM-AP.
#[test]
fn nrf_data_watchpoints() {
    use mimop::debug::DebugTarget;
    for (kind, reason, pc) in [
        (2, "watch:", "$02000020#"),
        (3, "rwatch:", "$04000020#"),
        (4, "awatch:", "$02000020#"),
    ] {
        let mut s = mimop_nrf52840::System::default();
        s.write_memory(0x20000000, &[1, 0x60, 1, 0x68, 0, 0xbe]);
        s.write_register(0, 15, 0x20000000);
        s.write_register(0, 0, 0x20000100);
        let log = rsp(
            s,
            &[
                "?",
                &format!("Z{kind},20000100,4"),
                "c",
                "pf",
                &format!("z{kind},20000100,4"),
                "D",
            ],
        );
        assert!(log.contains(reason) && log.contains(pc), "{log}");
    }
}

// RP2350 §3.7.4.11. Also exercise the shared adapter on v6-M and v7E-M.
#[test]
fn cortex_watch_packets() {
    fn check<T: mimop_gdb::GdbDebuggee>(sys: T) {
        let log = rsp(
            sys,
            &[
                "?",
                "Hg1",
                "Hc1",
                "M20000100,6:08600a6800be",
                "P1=00000020",
                "Pf=00010020",
                "Z4,20000001,1",
                "c",
                "pf",
                "z4,20000001,1",
                "Z3,20000000,4",
                "c",
                "pf",
                "z3,20000000,4",
                "D",
            ],
        );
        for reply in [
            "awatch:20000001",
            "$02010020#",
            "rwatch:20000000",
            "$04010020#",
        ] {
            assert!(log.contains(reply), "{reply} missing in {log}");
        }
    }
    let elf = debug_elf(0x10000000, &[]);
    let mut pico = mimop_rp2040::system::Rp2040System::new();
    pico.load_elf(&elf).unwrap();
    check(pico);
    let mut pico2 = mimop_rp2350::system::Rp2350System::new();
    pico2.load_elf(&elf).unwrap();
    check(mimop_rp2350::system::debug::Target::new(pico2, u64::MAX));
    let mut f411 = mimop_stm32f4::system::Stm32f411System::new(None);
    f411.load_elf(&debug_elf(FLASH, &[])).unwrap();
    check(f411);
}
