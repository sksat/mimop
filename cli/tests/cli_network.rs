//! `mimop run` with projects of several boards.
use mimop_testkit::scratch::ScratchDir;
use std::process::{Command, Output};

/// An Arduino UNO whose D8 follows D2, as a raw image.
const ECHO: [u16; 6] = [
    0x9a20, // sbi DDRB, 0
    0x994a, // sbic PIND, 2
    0x9a28, // sbi PORTB, 0
    0x9b4a, // sbis PIND, 2
    0x9828, // cbi PORTB, 0
    0xcffb, // rjmp .-8
];
const MANIFEST: &str = "format_version = 1
name = 'Round trips'
[[boards]]
id = 'a'
type = 'pico'
firmware = 'ping.elf'
[[boards]]
id = 'b'
type = 'arduino-uno'
firmware = 'echo.bin'
[[wires]]
connect = ['a.GP2', 'b.D2']
[[wires]]
connect = ['b.D8', 'a.GP3']
";

fn project(name: &str, manifest: &str) -> Option<ScratchDir> {
    let ping = mimop_testkit::firmware::build_asm(env!("CARGO_MANIFEST_DIR"), "link_ping")?;
    let dir = ScratchDir::new(name);
    std::fs::write(dir.join("ping.elf"), ping).unwrap();
    let echo: Vec<u8> = ECHO.iter().flat_map(|w| w.to_le_bytes()).collect();
    std::fs::write(dir.join("echo.bin"), echo).unwrap();
    std::fs::write(dir.join("mimop.toml"), manifest).unwrap();
    Some(dir)
}
fn mimop(dir: &ScratchDir, args: &[&str]) -> (Output, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .args(args)
        .current_dir(dir.path())
        .output()
        .unwrap();
    let stderr = String::from_utf8(output.stderr.clone()).unwrap();
    (output, stderr)
}

#[test]
fn boards_run_together() {
    let Some(dir) = project("network-run", MANIFEST) else {
        return;
    };
    let (output, stderr) = mimop(&dir, &["run", "--timeout", "3ms", "--verbose"]);
    assert!(output.status.success(), "{stderr}");
    assert_eq!(output.stdout, b"a: 10 round trips\n");
    assert!(stderr.contains("Elapsed: 3ms"), "{stderr}");
}

/// Two pins of one board, and a USB device that this firmware does not use.
#[test]
fn a_wire_on_one_board() {
    let text = MANIFEST.split("[[boards]]\nid = 'b'").next().unwrap();
    let text = format!("{text}usb_peer = 'keyboard'\n[[wires]]\nconnect = ['a.GP2', 'a.GP3']\n");
    let Some(dir) = project("network-loop", &text) else {
        return;
    };
    let (output, stderr) = mimop(&dir, &["run"]);
    assert!(output.status.success(), "{stderr}");
    assert_eq!(output.stdout, b"a: 10 round trips\n");
    let text = text.replace("keyboard", "toaster");
    std::fs::write(dir.join("mimop.toml"), text).unwrap();
    let (output, stderr) = mimop(&dir, &["run"]);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(
        stderr.contains("a: invalid argument: expected USB keyboard"),
        "{stderr}"
    );
}

#[test]
fn outputs_on_one_wire_are_reported() {
    let text = MANIFEST
        .replace("'a.GP2', 'b.D2'", "'a.GP2', 'b.D8'")
        .replace("'b.D8', 'a.GP3'", "'b.D2', 'a.GP3'");
    let Some(dir) = project("network-conflict", &text) else {
        return;
    };
    let (output, stderr) = mimop(&dir, &["run"]);
    assert!(output.status.success(), "{stderr}");
    assert!(
        stderr.contains("warning: two outputs drive a.GP2 and b.D8 to different levels at "),
        "{stderr}"
    );
}

#[test]
fn a_halt_names_the_board() {
    let Some(dir) = project("network-halt", MANIFEST) else {
        return;
    };
    let reserved = 0x9404u16.to_le_bytes();
    std::fs::write(dir.join("echo.bin"), reserved).unwrap();
    let (output, stderr) = mimop(&dir, &["run"]);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("HALTED: b: "), "{stderr}");
}

#[test]
fn errors() {
    let Some(dir) = project("network-errors", MANIFEST) else {
        return;
    };
    for (args, message) in [
        (&["run", "--timeout", "100tick"][..], "--timeout as a time"),
        (&["run", "--board", "pico"], "--board is not for projects"),
        (&["run", "--vcd", "x.vcd"], "--vcd is not for projects"),
        (&["check"], "needs a project with one board"),
    ] {
        let (output, stderr) = mimop(&dir, args);
        assert_eq!(output.status.code(), Some(2), "{args:?}: {stderr}");
        assert!(stderr.contains(message), "{args:?}: {stderr}");
    }
    for (from, to, message) in [
        ("a.GP2", "a.GP99", "a: no pin named \"GP99\""),
        ("'b.D2'", "'a.GP3'", "a.GP3 is already wired"),
        ("'pico'", "'pica'", "pica"),
    ] {
        std::fs::write(dir.join("mimop.toml"), MANIFEST.replace(from, to)).unwrap();
        let (output, stderr) = mimop(&dir, &["run"]);
        assert_eq!(output.status.code(), Some(2), "{to}: {stderr}");
        assert!(stderr.contains(message), "{to}: {stderr}");
    }
}

/// The project in `examples/`, with its firmware built as docs/projects.md describes.
fn example(name: &str, flags: &[&str], sources: [(&str, &[&str]); 2]) -> Option<ScratchDir> {
    if !mimop_testkit::firmware::require_tools(&["arm-none-eabi-gcc"]) {
        return None;
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let dir = ScratchDir::new(name);
    for (elf, sources) in sources {
        let output = Command::new("arm-none-eabi-gcc")
            .args(["-mthumb", "-nostdlib", "-ffreestanding", "-Os"])
            .args(flags)
            .args(sources)
            .arg("-o")
            .arg(dir.join(elf))
            .current_dir(&root)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    std::fs::copy(
        root.join("examples").join(name).join("mimop.toml"),
        dir.join("mimop.toml"),
    )
    .unwrap();
    Some(dir)
}

#[test]
fn uart_example() {
    const STARTUP: &str = "cli/tests/fixtures/scenario/_startup.s";
    let flags = [
        "-mcpu=cortex-m0plus",
        "-Tsoc/rp2040/tests/firmware/minimal.ld",
        "-Icli/tests/fixtures/scenario",
    ];
    let Some(dir) = example(
        "uart-ping-pong",
        &flags,
        [
            (
                "uart-ping.elf",
                &[STARTUP, "examples/uart-ping-pong/ping.c"],
            ),
            (
                "uart-pong.elf",
                &[STARTUP, "examples/uart-ping-pong/pong.c"],
            ),
        ],
    ) else {
        return;
    };
    let (output, stderr) = mimop(&dir, &["run", "--timeout", "510ms"]);
    assert!(output.status.success(), "{stderr}");
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "pong: ping 001\nping: pong 001\npong: ping 002\nping: pong 002\n"
    );
}

#[test]
fn ethernet_example() {
    const SOURCE: &str = "board/nucleo-h743zi2/tests/firmware/eth_ping.c";
    let flags = [
        "-mcpu=cortex-m7",
        "-Tboard/nucleo-h743zi2/tests/firmware/h743.ld",
    ];
    let Some(dir) = example(
        "ethernet-ping-pong",
        &flags,
        [
            ("eth-ping.elf", &["-DREPEAT", SOURCE]),
            ("eth-pong.elf", &["-DANSWER", SOURCE]),
        ],
    ) else {
        return;
    };
    let (output, stderr) = mimop(&dir, &["run", "--timeout", "1200ms"]);
    assert!(output.status.success(), "{stderr}");
    let output = String::from_utf8(output.stdout).unwrap();
    for line in [
        "ping: arp 192.168.1.1 is 02:00:00:00:00:02",
        "pong: received: ping 3",
        "ping: reply: pong 3",
    ] {
        assert!(output.lines().any(|l| l == line), "{output}");
    }
}
