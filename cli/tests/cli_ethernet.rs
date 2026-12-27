use essiun_testkit::{ethernet::*, firmware, scratch::ScratchDir};
use essiun_wave::pcap;
use std::{fs, process::Command};

fn cli(dir: &ScratchDir, args: &str, code: i32) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_essiun"))
        .current_dir(dir.path())
        .args(args.split_whitespace())
        .output()
        .unwrap();
    let err = String::from_utf8(out.stderr).unwrap();
    assert_eq!(out.status.code(), Some(code), "{args:?}: {err}");
    err
}

const BOARD: &str = "nucleo-h743zi2";

#[test]
fn rejects_invalid_options() {
    let dir = ScratchDir::new("eth-errors");
    let reject = |board, opts: &str, expected: &str| {
        let msg = cli(&dir, &format!("run hello.elf --board {board} {opts}"), 2);
        for part in expected.split('|') {
            assert!(msg.contains(part), "{opts}: {msg}");
        }
    };
    for flag in ["--ethernet", "--pcap out", "--pcap-in in --pcap-in-at 1ms"] {
        let name = flag.split_whitespace().next().unwrap();
        reject(
            "pico",
            flag,
            &format!("rp-pico has no Ethernet port ({name}"),
        );
        reject(
            BOARD,
            &format!("--semihosting {flag}"),
            &format!("--semihosting|{name}"),
        );
    }
    let input = "--pcap-in in --pcap-in-at 1ms";
    for debug in ["--gdb", "--bmp"] {
        for flag in ["--pcap out", input] {
            reject(
                BOARD,
                &format!("{debug} 1234 {flag}"),
                &format!("{debug}|--pcap"),
            );
        }
    }
    reject(
        BOARD,
        &format!("{input} --save-state state"),
        "--save-state|--pcap-in",
    );
    #[cfg(feature = "scenario")]
    reject(
        BOARD,
        &format!("{input} --scenario test.ts"),
        "--scenario|--pcap-in",
    );
    reject(BOARD, "--pcap-in in", "--pcap-in-at");
    reject(BOARD, "--pcap-in-at 1ms", "--pcap-in <FILE>");
    reject(BOARD, "--pcap-in in --pcap-in-at later", "invalid|later");
    let Some(elf) = firmware::build_h743_asm(env!("CARGO_MANIFEST_DIR"), "hello") else {
        return;
    };
    fs::write(dir.join("hello.elf"), elf).unwrap();
    requests(&dir, 5_000);
    reject(BOARD, input, "cable|--ethernet");
    fs::write(dir.join("in"), b"\x0a\x0d\x0d\x0a").unwrap();
    reject(BOARD, &format!("--ethernet {input}"), "in:|pcapng");
    reject(BOARD, "--pcap absent/out", "absent/out");
}

fn requests(dir: &ScratchDir, gap: u64) {
    let mut file = pcap::Writer::new(fs::File::create(dir.join("in")).unwrap()).unwrap();
    file.packet(123, &arp_request()).unwrap();
    file.packet(123 + gap, &EMBASSY.echo_request(b"echo"))
        .unwrap();
}

#[test]
fn startup_and_unplug() {
    let Some(elf) = firmware::build_h743_asm(env!("CARGO_MANIFEST_DIR"), "hello") else {
        return;
    };
    let dir = ScratchDir::new("eth-start");
    fs::write(dir.join("hello"), elf).unwrap();
    requests(&dir, 5_000);
    let run = format!("run hello --board {BOARD} --pcap out");
    let read = || fs::read(dir.join("out")).unwrap();
    cli(&dir, &format!("{run} --timeout 100 --save-state state"), 0);
    cli(
        &dir,
        "run --load-state state --ethernet --pcap-in in --pcap-in-at 0ms --pcap out",
        0,
    );
    assert_eq!(pcap::parse(&read()).unwrap()[0].ns, 0);

    fs::write(
        dir.join("events"),
        "version = 1\n[[event]]\ntick = 0\nethernet = 'plug'\n[[event]]\ntick = 100\nethernet = 'unplug'\n",
    ).unwrap();
    let args = format!("{run} --input events --pcap-in in --pcap-in-at 0ms --timeout 1000");
    let err = cli(&dir, &args, 0);
    assert!(
        err.contains("1 packet(s) dropped: cable unplugged"),
        "{err}"
    );
    assert!(
        err.contains("1 Ethernet frame(s) sent by the host did not reach the firmware"),
        "{err}"
    );
    let fast = read();
    assert_eq!(
        pcap::parse(&fast).unwrap(),
        [pcap::Packet {
            ns: 0,
            data: arp_request()
        }]
    );
    cli(&dir, &format!("{args} --vcd out.vcd"), 0);
    assert_eq!(fast, read());
    fs::write(dir.join("empty"), &fast[..24]).unwrap();
    let err = cli(
        &dir,
        &format!("{run} --pcap-in empty --pcap-in-at 0ms --timeout 100"),
        0,
    );
    assert!(err.contains("warning: empty: no packets to send"), "{err}");
    #[cfg(feature = "scenario")]
    {
        fs::write(
            dir.join("test.ts"),
            r#"export default async function(s: Scenario<"nucleo-h743zi2">) { await s.sleep("1us"); }"#,
        ).unwrap();
        let args = format!("{run} --scenario test.ts --ethernet --verbose --record-input log.toml");
        let err = cli(&dir, &args, 0);
        assert!(
            err.contains("pcap: 0 frames from the firmware, 0 from the host"),
            "{err}"
        );
        assert!(pcap::parse(&read()).unwrap().is_empty());
        assert!(
            fs::read_to_string(dir.join("log.toml"))
                .unwrap()
                .contains("plug")
        );
    }
}

fn replies(bytes: &[u8], start: u64) {
    let packets = pcap::parse(bytes).unwrap();
    let [arp, reply, udp, echo] = packets.as_slice() else {
        panic!("{packets:?}")
    };
    assert_eq!(arp.data, arp_request());
    check_arp(&reply.data);
    assert_eq!(udp.data, EMBASSY.echo_request(b"echo"));
    EMBASSY.check_echo(&echo.data, b"echo");
    assert_eq!([arp.ns, udp.ns], [start, start + 5_000_000]);
    for (tx, rx) in [(arp, reply), (udp, echo)] {
        assert!((1..3_000_000).contains(&(rx.ns - tx.ns)));
    }
}

fn embassy(name: &str) -> Option<ScratchDir> {
    let elf = firmware::build_h743_embassy_eth(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../board/nucleo-h743zi2"
    ))?;
    let dir = ScratchDir::new(name);
    fs::write(dir.join("echo"), elf).unwrap();
    Some(dir)
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow without optimization; ci.yml runs it with --release"
)]
fn embassy_echo() {
    let Some(dir) = embassy("eth-echo") else {
        return;
    };
    requests(&dir, 5_000_000);
    fs::write(
        dir.join("events"),
        "version = 1\n[[event]]\nt = '2001ms'\nethernet = 'unplug'\n",
    )
    .unwrap();
    let [h743, h753] = [BOARD, "nucleo-h753zi"].map(|board| echo_on_board(&dir, board));
    assert_eq!(h743, h753);
}

fn echo_on_board(dir: &ScratchDir, board: &str) -> Vec<u8> {
    let run = |cmd: &str, extra: &str| {
        let args =
            format!("{cmd} echo --board {board} --timeout 810000000 --pcap out --verbose {extra}");
        let err = cli(dir, &args, 0);
        assert!(
            err.contains("pcap: 2 frames from the firmware, 2 from the host"),
            "{err}"
        );
        let bytes = fs::read(dir.join("out")).unwrap();
        replies(&bytes, 2_000_000_001);
        bytes
    };
    // Choose an offset on a 400 MHz tick after the clock switch.
    let input = "--ethernet --pcap-in in --pcap-in-at 2000000001ns";
    let first = run("run", &format!("{input} --record-input log.toml"));
    assert_eq!(run("check", input), first);
    assert_eq!(run("run", "--input log.toml"), first);

    let err = cli(
        dir,
        &format!(
            "run echo --board {board} --timeout 810000000 --ethernet --input events --pcap-in in --pcap-in-at 2s --pcap out"
        ),
        0,
    );
    assert!(
        err.contains("1 packet(s) dropped: cable unplugged"),
        "{err}"
    );
    let packets = pcap::parse(&fs::read(dir.join("out")).unwrap()).unwrap();
    let [arp, reply] = packets.as_slice() else {
        panic!("{packets:?}")
    };
    assert_eq!(arp.data, arp_request());
    check_arp(&reply.data);
    // The first 400 MHz tick at or after 2 s depends on the clock switch.
    assert!((2_000_000_000..=2_000_000_002).contains(&arp.ns));
    assert!((arp.ns + 1..2_001_000_000).contains(&reply.ns));
    first
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow without optimization; ci.yml runs it with --release"
)]
fn before_link_up() {
    let Some(dir) = embassy("eth-early") else {
        return;
    };
    requests(&dir, 5_000);
    let err = cli(
        &dir,
        &format!(
            "run echo --board {BOARD} --ethernet --timeout 30000000 --pcap-in in --pcap-in-at 0ms --pcap out"
        ),
        0,
    );
    assert!(
        err.contains("2 Ethernet frame(s) sent by the host did not reach the firmware"),
        "{err}"
    );
    let packets = pcap::parse(&fs::read(dir.join("out")).unwrap()).unwrap();
    let [arp, udp] = packets.as_slice() else {
        panic!("{packets:?}")
    };
    assert_eq!(arp.data, arp_request());
    assert_eq!(udp.data, EMBASSY.echo_request(b"echo"));
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow without optimization; ci.yml runs it with --release"
)]
fn restored_steps_match_fast() {
    let Some(dir) = embassy("eth-steps") else {
        return;
    };
    requests(&dir, 5_000_000);
    cli(
        &dir,
        &format!("run echo --board {BOARD} --ethernet --timeout 800000000 --save-state state"),
        0,
    );
    cli(
        &dir,
        "run --load-state state --timeout 810000000 --pcap-in in --pcap-in-at 1ms --pcap in",
        0,
    );
    replies(&fs::read(dir.join("in")).unwrap(), 1_000_000);

    let mut file = pcap::Writer::new(fs::File::create(dir.join("in")).unwrap()).unwrap();
    for i in 0..20 {
        let ns = i * 100_000;
        file.packet(ns, &arp_request()).unwrap();
        file.packet(ns + (i % 2) * 50_000, &EMBASSY.echo_request(&[i as u8]))
            .unwrap();
    }
    let replay = |limit: &str| {
        cli(
            &dir,
            &format!("run --load-state state --pcap-in in --pcap-in-at 0ms --pcap out {limit}"),
            0,
        );
        fs::read(dir.join("out")).unwrap()
    };
    let steps = 1_000_000;
    let fast = replay(&format!("--timeout {}", 800_000_000 + steps));
    assert_eq!(fast, replay(&format!("--steps {steps}")));
    let packets = pcap::parse(&fast).unwrap();
    assert_eq!(packets.len(), 80);
    check_arp(&packets[2].data);
    EMBASSY.check_echo(&packets[3].data, &[0]);
}

#[cfg(unix)]
mod interrupt {
    use super::*;
    use essiun_wave::input::{Action, EthernetInput, InputScript};
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    fn interrupted(command: &str, extra: &[&str]) {
        let Some(elf) = firmware::build_h743_asm(env!("CARGO_MANIFEST_DIR"), "hello") else {
            return;
        };
        let dir = ScratchDir::new("eth-interrupt");
        fs::write(dir.join("hello"), elf).unwrap();
        if extra.contains(&"--scenario") {
            fs::write(
                dir.join("wait.ts"),
                r#"export default async function(s) { await s.sleep("100s"); }"#,
            )
            .unwrap();
        }
        let save_state = extra.contains(&"--save-state");
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_essiun"));
        cmd.current_dir(dir.path()).args([
            command,
            "hello",
            "--board",
            BOARD,
            "--timeout",
            "18446744073709551615",
            "--ethernet",
            "--pcap",
            "out",
        ]);
        if !save_state {
            cmd.args(["--record-input", "log.toml"]);
        }
        let mut child = cmd
            .args(extra)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let start = Instant::now();
        let mut sent = false;
        while child.try_wait().unwrap().is_none() {
            if start.elapsed() > Duration::from_secs(120) {
                let _ = child.kill();
                child.wait().unwrap();
                panic!("timed out (SIGINT sent: {sent})");
            }
            if !sent && fs::metadata(dir.join("out")).is_ok_and(|m| m.len() >= 24) {
                sent = Command::new("kill")
                    .arg("-INT")
                    .arg(child.id().to_string())
                    .status()
                    .unwrap()
                    .success();
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let out = child.wait_with_output().unwrap();
        let err = String::from_utf8(out.stderr).unwrap();
        assert_eq!(out.status.code(), Some(130), "{err}");
        assert!(err.contains("interrupted at tick"), "{err}");
        if command == "run" && extra.is_empty() {
            assert_eq!(out.stdout, b"hello\r\n0\r\n");
        }
        assert!(!err.contains("PASSED") && !err.contains("FAILED:"), "{err}");
        pcap::parse(&fs::read(dir.join("out")).unwrap()).unwrap();
        if save_state {
            assert!(!dir.join("state").exists());
            return;
        }
        let log =
            InputScript::from_toml(&fs::read_to_string(dir.join("log.toml")).unwrap()).unwrap();
        assert!(
            log.events
                .iter()
                .any(|e| matches!(e.action, Action::Ethernet(EthernetInput::Cable(true))))
        );
        if extra.contains(&"--vcd") {
            essiun_wave::vcd::reader::VcdCapture::parse(
                &fs::read_to_string(dir.join("wave")).unwrap(),
            )
            .unwrap();
        }
    }

    #[test]
    fn fast() {
        interrupted("run", &[]);
    }
    #[test]
    fn steps() {
        interrupted(
            "run",
            &["--steps", "18446744073709551615", "--save-state", "state"],
        );
    }
    #[test]
    fn vcd() {
        interrupted("run", &["--vcd", "wave"]);
    }
    #[cfg(feature = "scenario")]
    #[test]
    fn scenario() {
        interrupted("run", &["--scenario", "wait.ts"]);
    }
    #[test]
    fn check() {
        interrupted("check", &["--assert", "!halted"]);
    }
}

#[cfg(feature = "scenario")]
mod scenario {
    use super::*;

    fn ping() -> Option<ScratchDir> {
        let elf = firmware::build_h743_eth_ping()?;
        let dir = ScratchDir::new("eth-ping");
        fs::write(dir.join("ping"), elf).unwrap();
        Some(dir)
    }

    fn report(dir: &ScratchDir) -> serde_json::Value {
        serde_json::from_slice(&fs::read(dir.join("report.json")).unwrap()).unwrap()
    }

    #[test]
    fn udp_h743() {
        udp_example(BOARD);
    }

    #[test]
    #[cfg_attr(
        debug_assertions,
        ignore = "slow without optimization; ci.yml runs it with --release"
    )]
    fn udp_h753() {
        udp_example("nucleo-h753zi");
    }

    fn udp_example(board: &str) {
        let Some(dir) = ping() else { return };
        fs::write(
            dir.join("peer.ts"),
            include_str!("../../examples/scenarios/nucleo_eth_udp.ts"),
        )
        .unwrap();
        let run = format!("run ping --board {board} --pcap out");
        cli(
            &dir,
            &format!(
                "{run} --scenario peer.ts --record-input log.toml --scenario-report report.json"
            ),
            0,
        );
        let bytes = fs::read(dir.join("out")).unwrap();
        let frames = pcap::parse(&bytes).unwrap();
        assert_eq!(frames.len(), 10);
        assert_eq!(&frames[0].data[20..22], &[0, 1]);
        assert_eq!(frames[1].data, arp_reply());
        for n in 1..=3 {
            check_ping(&frames[2 * n].data, n as u8);
            assert_eq!(
                &frames[2 * n + 1].data[42..],
                format!("pong {n}").as_bytes()
            );
        }
        assert_eq!(frames[8].data, EMBASSY.echo_request(b"echo"));
        EMBASSY.check_echo(&frames[9].data, b"echo");
        let end = report(&dir)["end_tick"].as_u64().unwrap();
        cli(&dir, &format!("{run} --input log.toml --timeout {end}"), 0);
        assert_eq!(bytes, fs::read(dir.join("out")).unwrap());
    }

    const RUN: &str =
        "run ping --board nucleo-h743zi2 --scenario test.ts --scenario-report report.json";

    #[test]
    #[cfg_attr(
        debug_assertions,
        ignore = "slow without optimization; ci.yml runs it with --release"
    )]
    fn unplug_in_flight() {
        let Some(dir) = ping() else { return };
        fs::write(
            dir.join("test.ts"),
            r#"export default async function(s) {
    const e = s.ethernet;
    e.plug();
    await s.wait(e.frame(), {within:"120ms"});
    e.send(new Uint8Array(60));
    e.send(new Uint8Array(60));
    e.unplug();
}"#,
        )
        .unwrap();
        cli(&dir, RUN, 0);
        let outcome = report(&dir);
        assert_eq!(outcome["passed"], true);
        let warnings = outcome["warnings"].as_array().unwrap();
        assert_eq!(warnings.len(), 1);
        assert!(
            warnings[0]
                .as_str()
                .unwrap()
                .starts_with("2 Ethernet frame(s) sent by the host did not reach the firmware")
        );
    }

    #[test]
    #[cfg_attr(
        debug_assertions,
        ignore = "slow without optimization; ci.yml runs it with --release"
    )]
    fn unplug() {
        let Some(dir) = ping() else { return };
        fs::write(
            dir.join("test.ts"),
            r#"export default async function(s) {
    await s.wait(s.ethernet.frame(), {within:"120ms"});
    s.ethernet.unplug();
    await s.wait(s.uart(0).line("link down"), {within:"3ms"});
    s.ethernet.send(new Uint8Array(60));
}"#,
        )
        .unwrap();
        let err = cli(&dir, &format!("{RUN} --ethernet"), 1);
        assert!(
            err.contains("InputRejected") && err.contains("test.ts:5:"),
            "{err}"
        );
    }

    #[test]
    #[cfg_attr(
        debug_assertions,
        ignore = "slow without optimization; ci.yml runs it with --release"
    )]
    fn frame_timeout() {
        let Some(dir) = ping() else { return };
        fs::write(
            dir.join("test.ts"),
            r#"export default async function(s) {
    s.ethernet.plug();
    await s.wait(s.ethernet.frame({udp:{}}), {within:"103ms"});
}"#,
        )
        .unwrap();
        let err = cli(&dir, RUN, 1);
        assert!(err.contains("Timeout"), "{err}");
        assert_eq!(
            report(&dir)["failure"]["recent_frames"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn early_frame() {
        let Some(dir) = ping() else { return };
        fs::write(
            dir.join("test.ts"),
            r#"export default async function(s) {
    s.ethernet.plug();
    s.ethernet.send(new Uint8Array(60));
    await s.sleep("10us");
}"#,
        )
        .unwrap();
        let err = cli(&dir, RUN, 0);
        let warning = "1 Ethernet frame(s) sent by the host did not reach the firmware";
        assert_eq!(err.matches(warning).count(), 1, "{err}");
        assert_eq!(
            report(&dir)["warnings"]
                .to_string()
                .matches(warning)
                .count(),
            1
        );
    }

    #[test]
    fn unsupported() {
        let Some(elf) = firmware::build_asm(env!("CARGO_MANIFEST_DIR"), "timer_irq") else {
            return;
        };
        let dir = ScratchDir::new("eth-pico");
        fs::write(dir.join("pico"), elf).unwrap();
        fs::write(
            dir.join("test.ts"),
            "export default async function(s) { s.ethernet.plug(); }",
        )
        .unwrap();
        let err = cli(&dir, "run pico --board pico --scenario test.ts", 1);
        assert!(err.contains("unsupported Ethernet"), "{err}");
    }

    #[test]
    #[cfg_attr(
        debug_assertions,
        ignore = "slow without optimization; ci.yml runs it with --release"
    )]
    fn embassy_udp() {
        let Some(dir) = embassy("eth-restored") else {
            return;
        };
        cli(
            &dir,
            &format!("run echo --board {BOARD} --ethernet --timeout 800000000 --save-state state"),
            0,
        );
        fs::write(dir.join("test.ts"), r#"export default async function(s) {
    const host = {mac:"02:00:00:00:00:02", ip:"192.168.1.1", port:4660};
    const board = {mac:"02:00:00:00:00:01", ip:"192.168.1.2", port:7};
    s.ethernet.send(s.net.arp({op:"request", sender:host, target:{ip:board.ip}}));
    const arp = await s.wait(s.ethernet.frame({type:0x806}), {within:"3ms"});
    const reply = s.net.parse(arp.data).arp;
    if (reply?.op !== 2 || reply.sender.ip !== board.ip || reply.target.mac !== host.mac) throw Error("expected ARP reply");
    s.ethernet.send(s.net.udp({src:host, dst:board, payload:"echo"}));
    const echo = await s.wait(s.ethernet.frame({udp:{srcPort:7,dstPort:host.port}}), {within:"3ms"});
    if (s.net.text(s.net.parse(echo.data).udp.payload) !== "echo") throw Error("bad echo");
}"#).unwrap();
        let err = cli(&dir, "run --load-state state --scenario test.ts", 2);
        assert!(err.contains("cannot be combined with --scenario"), "{err}");
        // The CLI excludes session inputs on restore. Start a fresh runner on the saved board.
        use essiun_core::state::SaveState;
        use essiun_nucleo_h743zi2::NucleoH743zi2System;
        let mut board = NucleoH743zi2System::new();
        board
            .restore_state(&fs::read(dir.join("state")).unwrap())
            .unwrap();
        let result = essiun_scenario::ts::run_ts(
            &mut board,
            essiun_scenario::runner::RunConfig {
                seed: 0,
                limit_ticks: Some(810_000_000),
            },
            &fs::read_to_string(dir.join("test.ts")).unwrap(),
            "test.ts",
        )
        .unwrap();
        assert!(result.passed, "{result}");
    }
}
