use libtest_mimic::{Arguments, Failed, Trial};
use mimop_nucleo_h743zi2::NucleoH743zi2Wiring;
use mimop_nucleo_h753zi::NucleoH753ziWiring;
use mimop_stm32h743::mb1364::{Mb1364, Model};
use mimop_testkit::{hubris::*, os_layer::*};
use serde::Deserialize;
use std::{process::Command, sync::Arc};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    case: Vec<Case>,
    suite: Vec<Suite>,
    digest: Vec<Digest>,
    gimlet: gimlet::Case,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Digest {
    app: String,
    output: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Suite {
    board: String,
    app: String,
    output: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    name: String,
    board: String,
    app: String,
    output: String,
    ticks: u64,
    lenient: Vec<String>,
    op_limits: Vec<String>,
    task_starts: u64,
    led_name: String,
    led_period_ticks: u64,
    led_tolerance_ticks: u64,
    led_intervals: u32,
    led_timeout_ticks: u64,
}

fn led_scenario(c: &Case) -> String {
    // The PLL changes after reset, so scenario durations would use the wrong clock.
    format!(
        r#"import type {{ Scenario }} from "mimop-scenario";
export default async function (s: Scenario<"{board}">) {{
    const led = s.gpio("{pin}");
    const period = {period}n;
    const tolerance = {tolerance}n;
    let previous = (await s.wait(led.edge())).tick;
    for (let i = 0; i < {intervals}; i++) {{
        const edge = await s.wait(led.edge());
        const delta = edge.tick - previous;
        if (delta < period - tolerance || delta > period + tolerance) {{
            throw new Error(`{pin} interval ${{i + 1}} was ${{delta}} ticks, expected ${{period}} ± ${{tolerance}}`);
        }}
        previous = edge.tick;
    }}
}}
"#,
        board = c.board,
        pin = c.led_name,
        period = c.led_period_ticks,
        tolerance = c.led_tolerance_ticks,
        intervals = c.led_intervals
    )
}

fn run(env: &HubrisEnv, c: &Case) -> Result<(), String> {
    let dist = env.build(&c.app, &c.output);
    let zip = dist.join(format!("build-{}-image-default.zip", c.output));
    let tasks = task_names(&zip);
    let tasks: Vec<_> = tasks.iter().map(String::as_str).collect();
    assert!(!tasks.is_empty());
    humility_tasks(&dist, &zip, &c.board, &tasks);
    let elf = std::fs::read(dist.join("final.elf")).unwrap();
    match c.board.as_str() {
        "nucleo-h743zi2" => ethernet::<NucleoH743zi2Wiring>(&elf),
        "nucleo-h753zi" => ethernet::<NucleoH753ziWiring>(&elf),
        board => panic!("unknown MB1364 {board}"),
    }
    let scratch = mimop_testkit::scratch::ScratchDir::new("hubris-case");
    let execute = |ticks: u64, flag: &str, path: &std::path::Path| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mimop"));
        cmd.arg("run")
            .arg(dist.join("final.elf"))
            .args([
                "--board",
                &c.board,
                "--mmio",
                "strict",
                "--timeout",
                &format!("{}tick", ticks),
                flag,
            ])
            .arg(path);
        let run = capture(&mut cmd);
        let result = check_clean_exit(&run).and_then(|_| {
            check_mmio(&run.stderr, &c.lenient)?;
            check_warning_kinds(
                &run.stderr,
                "warning: operating condition: ",
                "operating-limit",
                &c.op_limits,
            )?;
            if flag == "--scenario"
                && !run.stdout.contains("scenario passed")
                && !run.stderr.contains("scenario passed")
            {
                return Err("LED scenario did not pass".into());
            }
            Ok(())
        });
        apply_known_failure(None, result, &run).map_err(|err| format!("{flag}: {err}"))
    };

    let coverage = scratch.join("cov.json");
    execute(c.ticks, "--coverage-json", &coverage)?;
    let json = std::fs::read_to_string(coverage).map_err(|e| format!("cov.json: {e}"))?;
    check_coverage(
        &std::fs::read(dist.join("kernel.elf")).unwrap(),
        &std::fs::read(dist.join("idle.elf")).unwrap(),
        &json,
        c.task_starts,
    )?;

    check_task_entries(&zip, &tasks, &json);

    let scenario = scratch.join("led.ts");
    std::fs::write(&scenario, led_scenario(c)).unwrap();
    execute(c.led_timeout_ticks, "--scenario", &scenario)
}

#[path = "hubris/gimlet.rs"]
mod gimlet;

fn main() {
    let args = Arguments::from_args();
    let manifest: Manifest = toml::from_str(include_str!("hubris/cases.toml")).unwrap();
    // The kernel suites alone take about an hour each without optimization, which would make a
    // plain `cargo test` in a checkout that has the submodule unusable.
    let required = std::env::var("MIMOP_REQUIRE_HUBRIS").as_deref() == Ok("1");
    let env = if cfg!(debug_assertions) && !required {
        Err("debug build; use --release or set MIMOP_REQUIRE_HUBRIS=1".to_owned())
    } else {
        HubrisEnv::detect(env!("CARGO_MANIFEST_DIR")).map(Arc::new)
    };
    if let Err(reason) = &env {
        eprintln!("hubris cases ignored: {reason}");
    }
    let mut trials: Vec<_> = manifest
        .case
        .into_iter()
        .map(|case| {
            let env = env.clone();
            let ignored = env.is_err();
            Trial::test(format!("{}::{}", case.name, case.board), move || {
                let env = env.map_err(Failed::from)?;
                run(&env, &case).map_err(Failed::from)
            })
            .with_ignored_flag(ignored)
        })
        .collect();
    {
        let case = manifest.gimlet;
        let env = env.clone();
        let ignored = env.is_err();
        trials.push(
            Trial::test(case.output.clone(), move || {
                let dist = env.map_err(Failed::from)?.build(&case.app, &case.output);
                gimlet::run(&dist, &case)
            })
            .with_ignored_flag(ignored),
        );
    }
    for case in manifest.digest {
        let env = env.clone();
        let ignored = env.is_err();
        trials.push(
            Trial::test(case.output.clone(), move || {
                let dist = env.map_err(Failed::from)?.build_with_overlay(
                    &case.app,
                    &case.output,
                    &[
                        ("app.toml", include_str!("hubris/hash/app.toml")),
                        ("Cargo.toml", include_str!("hubris/hash/Cargo.toml")),
                        ("build.rs", include_str!("hubris/hash/build.rs")),
                        ("src/main.rs", include_str!("hubris/hash/src/main.rs")),
                    ],
                );
                let zip = dist.join(format!("build-{}-image-default.zip", case.output));
                hash_test(&std::fs::read(dist.join("final.elf"))?, &zip)
            })
            .with_ignored_flag(ignored),
        );
    }
    for suite in manifest.suite {
        let env = env.clone();
        let ignored = env.is_err();
        trials.push(
            Trial::test(suite.output.clone(), move || {
                let dist = env.map_err(Failed::from)?.build(&suite.app, &suite.output);
                let zip = dist.join(format!("build-{}-image-default.zip", suite.output));
                let elf = std::fs::read(dist.join("final.elf"))?;
                match suite.board.as_str() {
                    "nucleo-h743zi2" => kernel_tests::<NucleoH743zi2Wiring>(&elf, &zip),
                    "nucleo-h753zi" => kernel_tests::<NucleoH753ziWiring>(&elf, &zip),
                    board => panic!("unknown MB1364 {board}"),
                }
            })
            .with_ignored_flag(ignored),
        );
    }
    libtest_mimic::run(&args, trials).exit();
}

#[path = "support/bmp.rs"]
mod bmp;
fn humility_tasks(dist: &std::path::Path, zip: &std::path::Path, board: &str, tasks: &[&str]) {
    use std::time::{Duration, Instant};

    let Some(binary) = std::env::var_os("MIMOP_HUMILITY") else {
        return;
    };
    let (_server, probe) = bmp::start(&dist.join("final.elf"), board);
    let run = |action: &str, timeout: Duration| {
        let mut cmd = Command::new("timeout");
        cmd.arg(timeout.as_secs().max(1).to_string()).arg(&binary);
        if action != "probe" {
            cmd.arg("-a").arg(zip);
        }
        cmd.args(["-p", &probe, action]).output().unwrap()
    };
    let limit = Duration::from_secs(60);
    let deadline = Instant::now() + limit;
    loop {
        let out = run("tasks", deadline.saturating_duration_since(Instant::now()));
        let stdout = String::from_utf8_lossy(&out.stdout);
        if out.status.success()
            && tasks
                .iter()
                .all(|task| stdout.split_whitespace().any(|s| s == *task))
        {
            break;
        }
        assert!(Instant::now() < deadline, "expected {tasks:?}, got {out:?}");
        std::thread::sleep(Duration::from_millis(250));
    }
    let regs = run("registers", limit);
    assert!(
        regs.status.success()
            && String::from_utf8_lossy(&regs.stdout)
                .lines()
                .any(|l| l.trim_start().starts_with("PC")),
        "{regs:?}"
    );
    let info = run("probe", limit);
    assert!(
        info.status.success() && String::from_utf8_lossy(&info.stdout).contains("STM32H7"),
        "{info:?}"
    );
}

fn ethernet<M: Model>(elf: &[u8]) {
    use mimop_core::{board::BoardSystem, time::Tick};

    use mimop_testkit::ethernet::*;
    fn advance<M: Model>(b: &mut Mb1364<M>, ticks: u64) {
        b.run_until(Tick(b.current_tick().0 + ticks));
        assert!(!b.is_halted(), "{}", b.debug_summary());
    }
    fn receive<M: Model>(b: &mut Mb1364<M>) -> Vec<u8> {
        for _ in 0..500 {
            advance(b, 2_000_000);
            let mut frames = b.take_ethernet_frames();
            if let Some(f) = frames.pop() {
                assert!(frames.is_empty(), "unexpected additional frames {frames:?}");
                return f.data;
            }
        }
        panic!("no Ethernet response {}", b.debug_summary())
    }
    let mut b = Mb1364::<M>::new();
    b.load_elf(elf).unwrap();
    b.plug_ethernet();
    let peer = check_broadcast(&receive(&mut b));
    let probe = b"resolve";
    b.push_ethernet_frame(peer.echo_request(probe)).unwrap();
    let reply = answer_solicitation(&receive(&mut b));
    b.push_ethernet_frame(reply).unwrap();
    peer.check_echo(&receive(&mut b), probe);
    b.push_ethernet_frame(peer.solicitation()).unwrap();
    peer.check_advertisement(&receive(&mut b));
    for i in 0..2 {
        if i == 1 {
            b.unplug_ethernet();
            advance(&mut b, 120_000_000);
            b.plug_ethernet();
            advance(&mut b, 80_000_000);
        }
        let data = [i + 1; 64];
        b.push_ethernet_frame(peer.echo_request(&data)).unwrap();
        peer.check_echo(&receive(&mut b), &data);
    }
}

fn check_task_entries(zip: &std::path::Path, tasks: &[&str], json: &str) {
    use std::collections::BTreeSet;
    #[derive(Deserialize)]
    struct Coverage {
        instructions: Vec<Instruction>,
    }
    #[derive(Deserialize)]
    struct Instruction {
        addr: u64,
    }
    let coverage: Coverage = serde_json::from_str(json).unwrap();
    let executed: BTreeSet<_> = coverage.instructions.into_iter().map(|i| i.addr).collect();
    for task in tasks {
        let entry = task_entry(zip, task);
        assert!(
            executed.contains(&entry),
            "{task} entry {entry:#x} never executed"
        );
    }
}

fn task_names(zip: &std::path::Path) -> Vec<String> {
    let files = Command::new("unzip").arg("-Z1").arg(zip).output().unwrap();
    assert!(files.status.success(), "{files:?}");
    let names = String::from_utf8(files.stdout).unwrap();
    names
        .lines()
        .filter_map(|p| p.strip_prefix("elf/task/"))
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

fn task_entry(zip: &std::path::Path, name: &str) -> u64 {
    use object::Object;
    let elf = task_elf(zip, name);
    object::File::parse(elf.as_slice()).unwrap().entry() & !1
}

fn task_elf(zip: &std::path::Path, name: &str) -> Vec<u8> {
    let out = Command::new("unzip")
        .arg("-p")
        .arg(zip)
        .arg(format!("elf/task/{name}"))
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    out.stdout
}

fn symbol(data: &[u8], name: &str) -> u32 {
    use object::{Object, ObjectSymbol};
    object::File::parse(data)
        .unwrap()
        .symbol_by_name(name)
        .unwrap_or_else(|| panic!("missing {name}"))
        .address() as u32
}

fn hash_test(elf: &[u8], zip: &std::path::Path) -> Result<(), Failed> {
    use mimop_core::{
        assert_dsl::MemWidth,
        board::{BoardSystem, MmioPolicy},
        time::Tick,
    };
    let base = symbol(&task_elf(zip, "hash"), "HASH_RESULTS");
    let mut b = Mb1364::<NucleoH753ziWiring>::new();
    b.set_mmio_policy(MmioPolicy::Strict)?;
    b.load_elf(elf)?;
    let mut entries = 0;
    let mut active = false;
    while b.current_tick() < Tick(20_000_000) {
        assert!(b.step_one(), "{}", b.debug_summary());
        let hash = b.soc().cpu().exception_number == 16 + 80;
        entries += u32::from(hash && !active);
        active = hash;
        if b.current_tick().0.is_multiple_of(256)
            && b.read_memory((base + 64).into(), MemWidth::U32) == Some(1)
        {
            assert!(entries >= 2, "only {entries} HASH IRQ entries");
            // Python hashlib.sha256(bytes(range(i, i + 192))).hexdigest() for i in (0, 64).
            let expected = [
                "8b4a544837a1a0280fa8a7c82865c27a1064b3cc6281fda0753566b9bb104a87",
                "63d8a813b3e4374a9a73de45131b3128eccbc56b00d347b2aab00e01ec41e6f4",
            ];
            for (i, digest) in expected.into_iter().enumerate() {
                let bytes = b
                    .soc()
                    .bus()
                    .memory_slice(base + 32 * i as u32, 32)
                    .unwrap();
                assert_eq!(
                    bytes.iter().map(|x| format!("{x:02x}")).collect::<String>(),
                    digest
                );
            }
            return Ok(());
        }
    }
    Err(format!(
        "HASH timed out after {entries} IRQ entries: {}",
        b.debug_summary()
    )
    .into())
}

fn kernel_tests<M: Model>(elf: &[u8], zip: &std::path::Path) -> Result<(), Failed> {
    use mimop_core::{assert_dsl::MemWidth, board::BoardSystem, time::Tick};
    let hiffy = task_elf(zip, "hiffy");
    let suite = task_elf(zip, "suite");
    let addr = |name| symbol(&hiffy, name);
    let (text, kick, ready, requests, errors, stack) = (
        addr("HIFFY_TEXT"),
        addr("HIFFY_KICK"),
        addr("HIFFY_READY"),
        addr("HIFFY_REQUESTS"),
        addr("HIFFY_ERRORS"),
        addr("HIFFY_RSTACK"),
    );
    let mut b = Mb1364::<M>::new();
    b.load_elf(elf).unwrap();
    let word = |b: &Mb1364<M>, a: u32| b.read_memory(a.into(), MemWidth::U32).unwrap() as u32;
    let wait = |b: &mut Mb1364<M>, count: u32| -> Result<(), String> {
        for _ in 0..1000 {
            b.run_until(Tick(b.current_tick().0 + 200_000));
            if b.is_halted() {
                return Err(b.debug_summary());
            }
            if word(b, errors) != 0 {
                return Err("HIF execution failed".into());
            }
            if word(b, ready) == 1 && word(b, requests) == count {
                return Ok(());
            }
        }
        Err(format!("timed out: {}", b.debug_summary()))
    };
    wait(&mut b, 0)?;
    // test-suite TESTS is a slice of (&str, &dyn Fn), two fat pointers per entry.
    let tests = symbol(&suite, "TESTS");
    let table = word(&b, tests);
    let count = word(&b, tests + 4);
    assert!((1..=256).contains(&count));
    let mut failures = Vec::new();
    for i in 0..count {
        let entry = table + i * 16;
        let ptr = word(&b, entry);
        let len = word(&b, entry + 4);
        assert!((1..256).contains(&len));
        let name = String::from_utf8(
            (0..len)
                .map(|j| b.read_memory((ptr + j).into(), MemWidth::U8).unwrap() as u8)
                .collect(),
        )?;
        // HIF postcard encoding of Push(id), Call(RunTest), Done. KICK must be last.
        let next = word(&b, requests) + 1;
        let mem = b.rtt_capability().unwrap().memory;
        assert_eq!(mem.write_memory(text, &[4, i as u8, 1, 0, 20]), 5);
        assert_eq!(mem.write_memory(kick, &1u32.to_le_bytes()), 4);
        if let Err(reason) = wait(&mut b, next) {
            eprintln!("{}::{name} ... FAILED ({reason})", M::BOARD_ID);
            failures.push(format!("{name}: {reason}"));
            // A stuck kernel must not prevent reporting independent cases.
            b = Mb1364::<M>::new();
            b.load_elf(elf).unwrap();
            wait(&mut b, 0)?;
            continue;
        }
        let mut result = [0; 7];
        assert_eq!(
            b.rtt_capability()
                .unwrap()
                .memory
                .read_memory(stack, &mut result),
            7
        );
        // FunctionResult::Success(1u32.to_le_bytes()), FunctionResult::Done.
        let passed = result == [0, 4, 1, 0, 0, 0, 2];
        eprintln!(
            "{}::{name} ... {}",
            M::BOARD_ID,
            if passed { "ok" } else { "FAILED" }
        );
        if !passed {
            failures.push(format!("{name}: {result:?}"))
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n").into())
    }
}

use mimop_core::board::BoardDebug as _;
