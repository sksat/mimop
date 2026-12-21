use std::path::PathBuf;
use std::process::Command;

const FLASH: u32 = 0x0800_0000;
const CODE_OFFSET: u32 = 0x40;

/// Minimal little-endian ELF32 / EM_ARM executable with one PT_LOAD.
fn debug_elf(load_addr: u32) -> Vec<u8> {
    let mut image = vec![0u8; CODE_OFFSET as usize];
    image[0..4].copy_from_slice(&0x2000_4000u32.to_le_bytes()); // SP
    image[4..8].copy_from_slice(&(load_addr + CODE_OFFSET + 1).to_le_bytes());
    image.extend_from_slice(&0x2001u16.to_le_bytes());
    image.extend_from_slice(&0x2102u16.to_le_bytes());
    image.extend_from_slice(&0xE7FEu16.to_le_bytes()); // b .

    const EHDR: u32 = 52;
    const PHDR: u32 = 32;
    let data_off = EHDR + PHDR;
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
    elf.extend_from_slice(&h16(1)); // e_phnum
    elf.extend_from_slice(&h16(40)); // e_shentsize
    elf.extend_from_slice(&h16(0)); // e_shnum
    elf.extend_from_slice(&h16(0)); // e_shstrndx
    assert_eq!(elf.len() as u32, EHDR);
    elf.extend_from_slice(&h32(1)); // PT_LOAD
    elf.extend_from_slice(&h32(data_off));
    elf.extend_from_slice(&h32(load_addr)); // p_vaddr
    elf.extend_from_slice(&h32(load_addr)); // p_paddr
    elf.extend_from_slice(&h32(image.len() as u32)); // p_filesz
    elf.extend_from_slice(&h32(image.len() as u32)); // p_memsz
    elf.extend_from_slice(&h32(7)); // RWX
    elf.extend_from_slice(&h32(4));
    elf.extend_from_slice(&image);
    elf
}

fn write_elf(load_addr: u32) -> (essiun_testkit::scratch::ScratchDir, PathBuf) {
    let dir = essiun_testkit::scratch::ScratchDir::new("cli-debug");
    let path = dir.join("loop.elf");
    std::fs::write(&path, debug_elf(load_addr)).unwrap();
    (dir, path)
}
#[test]
fn rtt_capabilities() {
    for (board, addr) in [
        ("nucleo-h743zi2", FLASH),
        ("nucleo-g071rb", FLASH),
        ("pico2", 0x20000100),
        ("xiao-rp2350", 0x20000100),
        ("arduino-uno", FLASH),
    ] {
        let (_dir, path) = write_elf(addr);
        let result = Command::new(env!("CARGO_BIN_EXE_essiun"))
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

const STM32_BOARDS: [&str; 6] = [
    "nucleo-h743zi2",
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
fn check_gdb(board: &str) {
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpStream,
        process::Stdio,
    };
    let (_dir, path) = write_elf(FLASH);
    let mut server = Command::new(env!("CARGO_BIN_EXE_essiun"))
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
            let mut conn = TcpStream::connect(addr.trim_end_matches('.')).unwrap();
            conn.write_all(b"$D#44").unwrap();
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
fn unsupported_gdb_lists_boards() {
    let (_dir, path) = write_elf(0x20000100);
    let result = Command::new(env!("CARGO_BIN_EXE_essiun"))
        .arg("run")
        .arg(path)
        .args(["--board", "pico2", "--gdb", "0"])
        .output()
        .unwrap();
    let log = String::from_utf8_lossy(&result.stderr);
    assert!(!result.status.success());
    for board in ["pico", "xiao-rp2040"].into_iter().chain(STM32_BOARDS) {
        assert!(log.contains(board), "{log}");
    }
}

#[test]
fn h743_bmp() {
    use std::{
        io::{BufRead, BufReader},
        process::Stdio,
    };
    if Command::new("probe-rs").arg("--version").output().is_err() {
        return;
    }
    let (_dir, path) = write_elf(FLASH);
    for args in [
        &["info"][..],
        &["read", "--chip", "STM32H743ZITx", "b32", "0xe000ed00", "1"],
    ] {
        let mut server = Command::new(env!("CARGO_BIN_EXE_essiun"))
            .arg("run")
            .arg(&path)
            .args(["--board", "nucleo-h743zi2", "--bmp", "0", "--verbose"])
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
        assert!(
            stdout.contains(if args[0] == "info" {
                "ambaapb"
            } else {
                "411fc271"
            }),
            "{stdout}"
        );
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
    let mut elf = debug_elf(FLASH);
    let start = elf.len() - 6;
    // adds r0, #1; str r0, [sp]; b back to adds
    elf[start..].copy_from_slice(&[1, 0x30, 0, 0x90, 0xfc, 0xe7]);
    std::fs::write(&path, elf).unwrap();
    let (_server, probe) = bmp::start(&path);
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
