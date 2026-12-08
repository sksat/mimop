use essiun_core::exec_observe::ExecObserver;
use essiun_coverage::{Collector, FirmwareInfo, folded, json, lcov};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::{fs, process::Command};

static NEXT: AtomicUsize = AtomicUsize::new(0);
fn tool(name: &str) -> bool {
    let found = Command::new(name).arg("--version").output().is_ok();
    if !found && std::env::var("ESSIUN_REQUIRE_FIRMWARE").as_deref() == Ok("1") {
        panic!("required firmware tool missing: {name}");
    }
    found
}

fn fixture(source: &str, assembler: &str, args: &[&str]) -> Option<Vec<u8>> {
    if !tool(assembler) {
        return None;
    }
    let dir = std::env::temp_dir().join(format!(
        "essiun-coverage-{}-{}-{}",
        std::process::id(),
        assembler,
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&dir).unwrap();
    let src = dir.join("fixture.s");
    let elf = dir.join("fixture.o");
    fs::write(&src, source).unwrap();
    let output = Command::new(assembler)
        .args(args)
        .arg(&src)
        .arg("-o")
        .arg(&elf)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let final_elf = if assembler == "arm-none-eabi-as" && args.contains(&"-g") {
        if !tool("arm-none-eabi-ld") {
            fs::remove_dir_all(dir).unwrap();
            return None;
        }
        let linked = dir.join("fixture.elf");
        let output = Command::new("arm-none-eabi-ld")
            .arg("-Ttext=0x1000")
            .arg("-e")
            .arg("start")
            .arg(&elf)
            .arg("-o")
            .arg(&linked)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        linked
    } else {
        elf
    };
    let bytes = fs::read(final_elf).unwrap();
    fs::remove_dir_all(dir).unwrap();
    Some(bytes)
}

#[test]
fn arm_dwarf_and_determinism() {
    let source = concat!(
        ".syntax unified\n.thumb\n.text\n",
        ".global start\n.type start,%function\nstart:\n bl target\n nop\n",
        ".size start,.-start\n",
        ".global target\n.type target,%function\ntarget:\n bx lr\n nop\n",
        ".size target,.-target\n",
    );
    let Some(bytes) = fixture(source, "arm-none-eabi-as", &["-g", "-mcpu=cortex-m0"]) else {
        return;
    };
    let firmware = FirmwareInfo::parse(&bytes).unwrap();
    assert!(firmware.lines.is_some());
    let source_path = firmware.lines.as_ref().unwrap().rows[0].file.clone();
    let start = firmware
        .symbols
        .functions
        .iter()
        .find(|f| f.name == "start")
        .unwrap()
        .start;
    let target = firmware
        .symbols
        .functions
        .iter()
        .find(|f| f.name == "target")
        .unwrap()
        .start;
    let mut c = Collector::new(firmware);
    c.retired(0, start, 0, 2);
    c.retired(0, target, 3, 1);
    c.retired(0, start + 4, 5, 1);
    c.finish(8);
    let a = (
        lcov::write(&c, None).unwrap(),
        json::coverage(&c),
        json::profile(&c),
        folded::write(&c),
    );
    let b = (
        lcov::write(&c, None).unwrap(),
        json::coverage(&c),
        json::profile(&c),
        folded::write(&c),
    );
    assert_eq!(a, b);
    assert_eq!(
        a.0,
        format!(
            "TN:\nSF:{source_path}\nFN:7,start\nFN:13,target\nFNDA:1,start\nFNDA:1,target\nFNF:2\nFNH:2\nDA:7,1\nDA:8,1\nDA:13,1\nDA:14,0\nLF:4\nLH:3\nend_of_record\n"
        )
    );
    let coverage: serde_json::Value = serde_json::from_str(&a.1).unwrap();
    assert_eq!(
        coverage,
        serde_json::json!({
            "schema_version": 1,
            "isa": "thumb",
            "instructions": [
                {"addr": start, "count": 1},
                {"addr": start + 4, "count": 1},
                {"addr": target, "count": 1},
            ],
            "functions": [
                {"name": "start", "start": start, "size": 6, "entries": 1, "retired": 2},
                {"name": "target", "start": target, "size": 4, "entries": 1, "retired": 1},
            ],
        })
    );
    let profile: serde_json::Value = serde_json::from_str(&a.2).unwrap();
    assert_eq!(
        profile,
        serde_json::json!({
            "schema_version": 1, "best_effort": true, "unit": "tick", "end_tick": 8,
            "cores": [{
                "core": 0, "first_tick": 0, "total_ticks": 8, "idle_ticks": 4,
                "functions": [
                    {"name": "start", "self_ticks": 3, "inclusive_ticks": 8, "retired": 2},
                    {"name": "target", "self_ticks": 1, "inclusive_ticks": 2, "retired": 1},
                ],
            }],
        })
    );
    assert_eq!(
        a.3,
        "core0;start 3\ncore0;start;[idle] 2\ncore0;start;start;[idle] 1\ncore0;start;target 1\ncore0;start;target;[idle] 1\n"
    );

    let mut entries = Collector::new(c.firmware.clone());
    entries.retired(0, start, 0, 1);
    entries.retired(0, start + 4, 1, 1);
    entries.retired(0, start, 2, 1);
    entries.exception_entry(0, 5, start + 4, start, 3);
    entries.retired(0, start, 3, 1);
    entries.core_reset(0, start, 4);
    entries.retired(0, start, 4, 1);
    entries.board_reset(5);
    entries.retired(0, start, 5, 1);
    entries.retired(1, start, 0, 1);
    assert!(
        lcov::write(&entries, None)
            .unwrap()
            .contains("FNDA:5,start")
    );
    let counted: serde_json::Value = serde_json::from_str(&json::coverage(&entries)).unwrap();
    assert_eq!(counted["functions"][0]["entries"], 5);

    let mut warm_cache = Collector::new(c.firmware.clone());
    warm_cache.retired(0, start + 4, 0, 1);
    warm_cache.retired(0, target + 2, 1, 1);
    warm_cache.retired(0, start + 4, 2, 1);
    warm_cache.retired(0, target, 3, 1);
    warm_cache.retired(0, target + 2, 4, 1);
    warm_cache.retired(0, start, 5, 1);
    warm_cache.retired(0, start, 6, 1);
    assert_eq!(warm_cache.function_entries(), vec![2, 1]);
}

#[test]
fn no_dwarf_keeps_json() {
    let Some(bytes) = fixture(
        ".text\n.global start\n.type start,%function\nstart:\n nop\n.size start,.-start\n",
        "arm-none-eabi-as",
        &["-mcpu=cortex-m0"],
    ) else {
        return;
    };
    let c = Collector::new(FirmwareInfo::parse(&bytes).unwrap());
    assert!(
        lcov::write(&c, None)
            .unwrap_err()
            .contains(c.firmware.lines_error.as_deref().unwrap())
    );
    assert!(json::coverage(&c).contains("\"isa\":\"thumb\""));
}

#[test]
fn avr_object() {
    let Some(bytes) = fixture(
        ".text\n.global start\n.type start,@function\nstart:\n rcall target\n nop\ntarget:\n ret\n.size start,.-start\n",
        "avr-as",
        &["-g"],
    ) else {
        return;
    };
    let firmware = FirmwareInfo::parse(&bytes).unwrap();
    assert_eq!(firmware.isa.as_str(), "avr");
    assert_eq!(firmware.image.read_u16(0).unwrap() & 0xf000, 0xd000);
}
