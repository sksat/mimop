//! Firmware build utilities for tests and benchmarks.
//!
//! Builds assembly and C firmware ELFs using arm-none-eabi toolchain.
//! Returns `None` if the toolchain is not available, allowing callers to skip gracefully.

use std::path::{Path, PathBuf};
use std::process::Command;

/// Default firmware source directory relative to the workspace root.
/// Callers should pass `env!("CARGO_MANIFEST_DIR")` and resolve from there.
fn firmware_dir(manifest_dir: &str) -> PathBuf {
    // All firmware sources live in soc/rp2040/tests/firmware/
    let manifest = Path::new(manifest_dir);
    // Walk up to workspace root and resolve from there
    let candidates = [
        manifest.join("tests/firmware"), // soc/rp2040 crate itself
        manifest.join("../../soc/rp2040/tests/firmware"), // board/* or web/bindings
        manifest.join("../soc/rp2040/tests/firmware"), // cli, testkit
    ];
    for c in &candidates {
        if c.join("minimal.ld").exists() {
            return c.to_path_buf();
        }
    }
    // Fallback
    candidates[0].clone()
}

/// Resolve the RP2350 M33 firmware directory.
fn m33_firmware_dir(manifest_dir: &str) -> PathBuf {
    let manifest = Path::new(manifest_dir);
    let candidates = [
        manifest.join("tests/firmware"), // soc/rp2350 itself
        manifest.join("../../soc/rp2350/tests/firmware"),
        manifest.join("../soc/rp2350/tests/firmware"),
    ];
    for c in &candidates {
        if c.join("minimal.ld").exists() {
            return c.to_path_buf();
        }
    }
    candidates[0].clone()
}

fn has_tool(name: &str) -> bool {
    Command::new(name).arg("--version").output().is_ok()
}

/// Per-invocation scratch directory for build artifacts (.o / .elf).
///
/// Artifacts used to be written next to the sources in `tests/firmware/`,
/// which races when multiple test *binaries* build the same firmware
/// concurrently under one `cargo test` run (observed as flaky E2E
/// failures: one binary reads a half-written ELF). A unique
/// pid + sequence scratch dir makes every build independent.
fn build_scratch_dir() -> Option<PathBuf> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "essiun-fw-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

/// Build a Cortex-M33 C firmware ELF with a separate startup assembly.
///
/// Expects `{name}.c` and `{name}_startup.s` in the M33 firmware directory.
/// Compiles with `-mcpu=cortex-m33 -mthumb -O2 -nostdlib -ffreestanding` to
/// exercise realistic GCC code generation. Returns `None` if the toolchain
/// is not available.
pub fn build_m33_c(manifest_dir: &str, name: &str) -> Option<Vec<u8>> {
    let dir = m33_firmware_dir(manifest_dir);
    let out = build_scratch_dir()?;
    let c_src = dir.join(format!("{name}.c"));
    let s_src = dir.join(format!("{name}_startup.s"));
    let c_obj = out.join(format!("{name}.o"));
    let s_obj = out.join(format!("{name}_startup.o"));
    let elf = out.join(format!("{name}.elf"));

    if !has_tool("arm-none-eabi-gcc") || !has_tool("arm-none-eabi-ld") {
        return None;
    }

    if !Command::new("arm-none-eabi-gcc")
        .args([
            "-mcpu=cortex-m33",
            "-mthumb",
            "-nostdlib",
            "-ffreestanding",
            "-O2",
            "-c",
        ])
        .arg(&c_src)
        .arg("-o")
        .arg(&c_obj)
        .status()
        .ok()?
        .success()
    {
        return None;
    }

    if !Command::new("arm-none-eabi-as")
        .args(["-mcpu=cortex-m33", "-mthumb"])
        .arg(&s_src)
        .arg("-o")
        .arg(&s_obj)
        .status()
        .ok()?
        .success()
    {
        return None;
    }

    if !Command::new("arm-none-eabi-ld")
        .arg("-T")
        .arg(dir.join("minimal.ld"))
        .arg(&s_obj)
        .arg(&c_obj)
        .arg("-o")
        .arg(&elf)
        .status()
        .ok()?
        .success()
    {
        return None;
    }

    std::fs::read(&elf).ok()
}

/// Build a Cortex-M33 C firmware ELF for the hard-float FPv5-SP-D16 ABI.
///
/// Like [`build_m33_c`] (`{name}.c` + `{name}_startup.s`, `-O2`,
/// freestanding), but compiled with `-mfloat-abi=hard -mfpu=fpv5-sp-d16
/// -mfp16-format=ieee -fno-math-errno` so GCC emits the FPv5 instructions
/// (VRINT*, VSEL, VMAXNM, fixed-point / half-precision VCVT, VPUSH/VPOP,
/// ...), and linked through the GCC driver against the matching hard-float
/// `libgcc` (soft-float double helpers). The startup file must enable
/// CPACR.CP10/CP11. Returns `None` if the toolchain (or its hard-float
/// multilib) is not available.
pub fn build_m33_c_hardfp(manifest_dir: &str, name: &str) -> Option<Vec<u8>> {
    const FLAGS: [&str; 5] = [
        "-mcpu=cortex-m33",
        "-mthumb",
        "-mfloat-abi=hard",
        "-mfpu=fpv5-sp-d16",
        "-mfp16-format=ieee",
    ];
    let dir = m33_firmware_dir(manifest_dir);
    let out = build_scratch_dir()?;
    let c_src = dir.join(format!("{name}.c"));
    let s_src = dir.join(format!("{name}_startup.s"));
    let c_obj = out.join(format!("{name}.o"));
    let s_obj = out.join(format!("{name}_startup.o"));
    let elf = out.join(format!("{name}.elf"));

    if !has_tool("arm-none-eabi-gcc") {
        return None;
    }

    let ok = |cmd: &mut Command| cmd.status().ok().is_some_and(|s| s.success());
    if !ok(Command::new("arm-none-eabi-gcc")
        .args(FLAGS)
        .args(["-O2", "-ffreestanding", "-fno-math-errno", "-c"])
        .arg(&c_src)
        .arg("-o")
        .arg(&c_obj))
    {
        return None;
    }
    if !ok(Command::new("arm-none-eabi-gcc")
        .args(FLAGS)
        .arg("-c")
        .arg(&s_src)
        .arg("-o")
        .arg(&s_obj))
    {
        return None;
    }
    if !ok(Command::new("arm-none-eabi-gcc")
        .args(FLAGS)
        .args(["-nostdlib", "-T"])
        .arg(dir.join("minimal.ld"))
        .arg(&s_obj)
        .arg(&c_obj)
        .arg("-lgcc")
        .arg("-o")
        .arg(&elf))
    {
        return None;
    }

    std::fs::read(&elf).ok()
}

/// Build a Cortex-M33 assembly firmware ELF (.s → .o → .elf).
///
/// Uses `arm-none-eabi-as -mcpu=cortex-m33 -mthumb` (with the firmware
/// directory on the `.include` path, e.g. for the vendored pico-sdk DCP
/// macros) and the linker script at `soc/rp2350/tests/firmware/minimal.ld`.
/// Returns `None` if the toolchain is not available, allowing callers to
/// skip gracefully.
pub fn build_m33_asm(manifest_dir: &str, name: &str) -> Option<Vec<u8>> {
    let dir = m33_firmware_dir(manifest_dir);
    let out = build_scratch_dir()?;
    let src = dir.join(format!("{name}.s"));
    let obj = out.join(format!("{name}.o"));
    let elf = out.join(format!("{name}.elf"));

    if !has_tool("arm-none-eabi-as") || !has_tool("arm-none-eabi-ld") {
        return None;
    }

    if !Command::new("arm-none-eabi-as")
        .args(["-mcpu=cortex-m33", "-mthumb"])
        .arg("-I")
        .arg(&dir)
        .arg(&src)
        .arg("-o")
        .arg(&obj)
        .status()
        .ok()?
        .success()
    {
        return None;
    }

    if !Command::new("arm-none-eabi-ld")
        .arg("-T")
        .arg(dir.join("minimal.ld"))
        .arg(&obj)
        .arg("-o")
        .arg(&elf)
        .status()
        .ok()?
        .success()
    {
        return None;
    }

    std::fs::read(&elf).ok()
}

/// Build an assembly-only firmware ELF (.s → .o → .elf).
pub fn build_asm(manifest_dir: &str, name: &str) -> Option<Vec<u8>> {
    let dir = firmware_dir(manifest_dir);
    let out = build_scratch_dir()?;
    let src = dir.join(format!("{name}.s"));
    let obj = out.join(format!("{name}.o"));
    let elf = out.join(format!("{name}.elf"));

    if !has_tool("arm-none-eabi-as") {
        return None;
    }

    if !Command::new("arm-none-eabi-as")
        .args(["-mcpu=cortex-m0plus", "-mthumb"])
        .arg(&src)
        .arg("-o")
        .arg(&obj)
        .status()
        .ok()?
        .success()
    {
        return None;
    }

    if !Command::new("arm-none-eabi-ld")
        .arg("-T")
        .arg(dir.join("minimal.ld"))
        .arg(&obj)
        .arg("-o")
        .arg(&elf)
        .status()
        .ok()?
        .success()
    {
        return None;
    }

    std::fs::read(&elf).ok()
}

/// Build a C firmware ELF with a separate startup assembly file.
/// Expects `{name}_startup.s` and `{name}.c` in the firmware directory.
pub fn build_c(manifest_dir: &str, name: &str) -> Option<Vec<u8>> {
    let dir = firmware_dir(manifest_dir);
    let out = build_scratch_dir()?;
    let c_src = dir.join(format!("{name}.c"));
    let s_src = dir.join(format!("{name}_startup.s"));
    let c_obj = out.join(format!("{name}.o"));
    let s_obj = out.join(format!("{name}_startup.o"));
    let elf = out.join(format!("{name}.elf"));

    if !has_tool("arm-none-eabi-gcc") {
        return None;
    }

    if !Command::new("arm-none-eabi-gcc")
        .args([
            "-mcpu=cortex-m0plus",
            "-mthumb",
            "-nostdlib",
            "-ffreestanding",
            "-Os",
            "-c",
        ])
        .arg(&c_src)
        .arg("-o")
        .arg(&c_obj)
        .status()
        .ok()?
        .success()
    {
        return None;
    }

    if !Command::new("arm-none-eabi-as")
        .args(["-mcpu=cortex-m0plus", "-mthumb"])
        .arg(&s_src)
        .arg("-o")
        .arg(&s_obj)
        .status()
        .ok()?
        .success()
    {
        return None;
    }

    if !Command::new("arm-none-eabi-ld")
        .arg("-T")
        .arg(dir.join("minimal.ld"))
        .arg(&s_obj)
        .arg(&c_obj)
        .arg("-o")
        .arg(&elf)
        .status()
        .ok()?
        .success()
    {
        return None;
    }

    std::fs::read(&elf).ok()
}

// === AVR firmware build (clang-based, no avr-gcc needed) ===

fn avr_firmware_dir(manifest_dir: &str) -> PathBuf {
    let manifest = Path::new(manifest_dir);
    let candidates = [
        manifest.join("tests/firmware"), // soc/atmega328p crate itself
        manifest.join("../../soc/atmega328p/tests/firmware"), // board/* or web/bindings
        manifest.join("../soc/atmega328p/tests/firmware"), // cli, testkit
    ];
    for c in &candidates {
        if c.join("blink.S").exists() {
            return c.to_path_buf();
        }
    }
    candidates[0].clone()
}

/// Build an AVR assembly firmware ELF using clang.
/// Returns `None` if clang or avr-ld is not available.
/// Panics if the toolchain is present but the build fails (to avoid silent skip).
pub fn build_avr_asm(manifest_dir: &str, name: &str) -> Option<Vec<u8>> {
    let dir = avr_firmware_dir(manifest_dir);
    let out = build_scratch_dir()?;
    let src = dir.join(format!("{name}.S"));
    let elf = out.join(format!("{name}.elf"));

    if !has_tool("clang") || !has_tool("avr-ld") {
        return None;
    }

    // Probe: check if clang actually supports --target=avr
    let probe = Command::new("clang")
        .args([
            "--target=avr",
            "-mmcu=atmega328p",
            "-x",
            "assembler",
            "-c",
            "-",
            "-o",
            "/dev/null",
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    if !probe.is_ok_and(|s| s.success()) {
        return None; // clang doesn't support AVR (e.g. Apple clang)
    }

    // clang can assemble + link AVR in one step
    let output = Command::new("clang")
        .args([
            "--target=avr",
            "-mmcu=atmega328p",
            "-nostdlib",
            "-Wl,-e,__start",
        ])
        .arg(&src)
        .arg("-o")
        .arg(&elf)
        .output()
        .expect("failed to run clang");

    assert!(
        output.status.success(),
        "AVR firmware build failed for {name}:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    Some(std::fs::read(&elf).expect("failed to read built ELF"))
}

/// Build an Arduino (PlatformIO) firmware, returning the .hex file contents.
/// Returns `None` if `uv` is not available or the build fails.
///
/// `manifest_dir`: the calling crate's `CARGO_MANIFEST_DIR`.
/// `env_name`: the PlatformIO env to build (matches a `[env:<env_name>]`
///   section in `platformio.ini`, by convention the sketch file stem —
///   e.g. `"blink"` for `src/blink.cpp`).
///
/// The PlatformIO project lives at `{manifest_dir}/tests/firmware-pio/`.
/// PlatformIO version is pinned in `pyproject.toml`; `uv run pio run -e <env>`
/// handles venv creation and dependency installation automatically.
pub fn build_pio_hex(manifest_dir: &str, env_name: &str) -> Option<Vec<u8>> {
    let dir = Path::new(manifest_dir).join("tests/firmware-pio");
    if !dir.join("platformio.ini").exists() {
        return None;
    }

    if !has_tool("uv") {
        return None;
    }

    let output = Command::new("uv")
        .args(["run", "pio", "run", "-e", env_name])
        .current_dir(&dir)
        .output()
        .expect("failed to run uv");

    if !output.status.success() {
        eprintln!(
            "PlatformIO build failed for env '{env_name}' (treating as unavailable):\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        return None;
    }

    let hex_path = dir.join(format!(".pio/build/{env_name}/firmware.hex"));
    Some(std::fs::read(&hex_path).expect("failed to read PlatformIO firmware.hex"))
}

/// Resolve the firmware-rs project directory.
fn firmware_rs_dir(manifest_dir: &str) -> PathBuf {
    let manifest = Path::new(manifest_dir);
    let candidates = [
        manifest.join("tests/firmware-rs"), // soc/rp2040 crate itself
        manifest.join("../../soc/rp2040/tests/firmware-rs"), // board/* or web/bindings
        manifest.join("../soc/rp2040/tests/firmware-rs"), // cli, testkit
    ];
    for c in &candidates {
        if c.join("Cargo.toml").exists() {
            return c.to_path_buf();
        }
    }
    candidates[0].clone()
}

/// Build an embedded Rust firmware ELF from the firmware-rs project.
/// Returns the ELF bytes, or None if build fails.
pub fn build_rs(manifest_dir: &str, bin_name: &str) -> Option<Vec<u8>> {
    let dir = firmware_rs_dir(manifest_dir);
    let output = Command::new("cargo")
        .args(["build", "--release", "--bin", bin_name])
        .env_remove("CARGO_TARGET_DIR")
        .current_dir(&dir)
        .output()
        .ok()?;
    if !output.status.success() {
        eprintln!(
            "firmware-rs build failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        return None;
    }

    let elf_path = dir.join(format!("target/thumbv6m-none-eabi/release/{bin_name}"));
    std::fs::read(&elf_path).ok()
}
