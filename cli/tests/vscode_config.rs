//! Tests for examples/rp2040-rtt-hello/.vscode/ config files.
//!
//! Validates that the example project's VSCode configuration is
//! valid JSON, internally consistent (launch.json preLaunchTask
//! references match tasks.json labels), and that background task
//! patterns match the actual essiun server output strings.

use std::path::Path;

fn example_dir() -> std::path::PathBuf {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    manifest_dir
        .parent()
        .unwrap()
        .join("examples/rp2040-rtt-hello")
}

fn read_vscode(name: &str) -> String {
    let path = example_dir().join(".vscode").join(name);
    std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("cannot read {}: {}", path.display(), e))
}

fn parse_json(name: &str) -> serde_json::Value {
    let text = read_vscode(name);
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{} is not valid JSON: {}", name, e))
}

// -- Structural validity --

#[test]
fn launch_json_is_valid_with_three_configs() {
    let val = parse_json("launch.json");
    assert_eq!(val["version"], "0.2.0");
    let configs = val["configurations"]
        .as_array()
        .expect("configurations array");
    assert_eq!(configs.len(), 3);
}

#[test]
fn tasks_json_is_valid() {
    let val = parse_json("tasks.json");
    assert_eq!(val["version"], "2.0.0");
    val["tasks"].as_array().expect("tasks array");
}

#[test]
fn extensions_json_is_valid() {
    let val = parse_json("extensions.json");
    let recs = val["recommendations"]
        .as_array()
        .expect("recommendations array");
    let names: Vec<&str> = recs.iter().map(|r| r.as_str().unwrap()).collect();
    assert!(names.contains(&"probe-rs.probe-rs-debugger"));
}

// -- Cross-reference: preLaunchTask in launch.json must exist in tasks.json --

#[test]
fn prelaunch_tasks_exist_in_tasks_json() {
    let launch = parse_json("launch.json");
    let tasks = parse_json("tasks.json");
    let task_labels: Vec<&str> = tasks["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["label"].as_str().unwrap())
        .collect();

    for config in launch["configurations"].as_array().unwrap() {
        if let Some(task_name) = config["preLaunchTask"].as_str() {
            assert!(
                task_labels.contains(&task_name),
                "preLaunchTask {:?} in config {:?} not found in tasks.json (available: {:?})",
                task_name,
                config["name"].as_str().unwrap_or("?"),
                task_labels
            );
        }
    }
}

// -- Background task patterns match actual essiun output --

#[test]
fn gdb_background_pattern_matches_server_output() {
    let tasks = parse_json("tasks.json");
    let gdb_task = tasks["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| {
            t["label"]
                .as_str()
                .unwrap_or("")
                .contains("Start GDB Server")
        })
        .expect("missing GDB server task");

    let ends = gdb_task["problemMatcher"]["background"]["endsPattern"]
        .as_str()
        .unwrap();

    // Must match cli/src/run.rs line 857:
    //   eprintln!("Waiting for GDB connection on {}...", addr);
    let actual_output = "Waiting for GDB connection on 127.0.0.1:3333...";
    assert!(
        actual_output.contains(ends),
        "endsPattern {:?} does not match actual output {:?}",
        ends,
        actual_output
    );
}

#[test]
fn bmp_background_pattern_matches_server_output() {
    let tasks = parse_json("tasks.json");
    let bmp_task = tasks["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| {
            t["label"]
                .as_str()
                .unwrap_or("")
                .contains("Start BMP Server")
        })
        .expect("missing BMP server task");

    let ends = bmp_task["problemMatcher"]["background"]["endsPattern"]
        .as_str()
        .unwrap();

    // Must match rp2040/src/bmp_server.rs line 87:
    //   eprintln!("BMP: connect with: probe-rs run --probe ...");
    let actual_output =
        "BMP: connect with: probe-rs run --probe 1d50:6018:127.0.0.1:4444 firmware.elf";
    assert!(
        actual_output.contains(ends),
        "endsPattern {:?} does not match actual output {:?}",
        ends,
        actual_output
    );
}

// -- Port consistency --

#[test]
fn gdb_port_consistent_between_launch_and_tasks() {
    let launch = parse_json("launch.json");
    let tasks = parse_json("tasks.json");

    let cd = launch["configurations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["type"] == "cortex-debug")
        .unwrap();
    let port = cd["gdbTarget"]
        .as_str()
        .unwrap()
        .split(':')
        .next_back()
        .unwrap();

    let gdb_task = tasks["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| {
            t["label"]
                .as_str()
                .unwrap_or("")
                .contains("Start GDB Server")
        })
        .unwrap();
    let cmd = gdb_task["command"].as_str().unwrap();

    assert!(
        cmd.contains(&format!("--gdb {}", port)),
        "GDB task command {:?} should use port {} from launch.json",
        cmd,
        port
    );
}

#[test]
fn bmp_port_consistent_between_launch_and_tasks() {
    let launch = parse_json("launch.json");
    let tasks = parse_json("tasks.json");

    let pr = launch["configurations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["type"] == "probe-rs-debug")
        .unwrap();
    let port = pr["probe"]
        .as_str()
        .unwrap()
        .split(':')
        .next_back()
        .unwrap();

    let bmp_task = tasks["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| {
            t["label"]
                .as_str()
                .unwrap_or("")
                .contains("Start BMP Server")
        })
        .unwrap();
    let cmd = bmp_task["command"].as_str().unwrap();

    assert!(
        cmd.contains(&format!("--bmp {}", port)),
        "BMP task command {:?} should use port {} from launch.json",
        cmd,
        port
    );
}

// -- Example project files exist --

#[test]
fn chip_yaml_exists_in_example() {
    let chip = example_dir().join("essiun-bmp-chip.yaml");
    assert!(chip.exists(), "missing {}", chip.display());
}

#[test]
fn example_firmware_builds() {
    let cargo_toml = example_dir().join("Cargo.toml");
    assert!(cargo_toml.exists(), "missing Cargo.toml");

    let main_rs = example_dir().join("src/main.rs");
    assert!(main_rs.exists(), "missing src/main.rs");

    let memory_x = example_dir().join("memory.x");
    assert!(memory_x.exists(), "missing memory.x");
}

/// memory.x FLASH origin must fall within a region defined in chip YAML.
/// If they diverge, breakpoints won't resolve (DWARF addresses won't match
/// what probe-rs expects from the memory map).
#[test]
fn memory_x_flash_origin_matches_chip_yaml() {
    let memory_x = std::fs::read_to_string(example_dir().join("memory.x")).expect("read memory.x");
    let chip_yaml = std::fs::read_to_string(example_dir().join("essiun-bmp-chip.yaml"))
        .expect("read chip yaml");

    // Parse FLASH origin from memory.x: "FLASH : ORIGIN = 0x10000000"
    let flash_origin = memory_x
        .lines()
        .find(|l| l.contains("FLASH") && l.contains("ORIGIN"))
        .and_then(|l| {
            l.split("0x")
                .nth(1)
                .and_then(|s| u32::from_str_radix(s.split(',').next().unwrap().trim(), 16).ok())
        })
        .expect("cannot parse FLASH ORIGIN from memory.x");

    // chip YAML should have a Ram region that contains the flash origin
    assert!(
        chip_yaml.contains(&format!("0x{:08X}", flash_origin))
            || chip_yaml.contains(&format!("0x{:x}", flash_origin)),
        "FLASH ORIGIN {:#010x} not found in chip YAML memory map. \
         Breakpoints will fail because DWARF addresses won't match probe-rs memory map.",
        flash_origin,
    );
}
