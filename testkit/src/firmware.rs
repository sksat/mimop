//! Firmware build utilities for tests and benchmarks.
//!
//! Builds assembly and C firmware ELFs using arm-none-eabi toolchain.
//! Returns `None` if the toolchain is not available, allowing callers to skip gracefully.

use std::path::{Path, PathBuf};
use std::process::Command;

/// Default firmware source directory relative to the workspace root.
/// Callers should pass `env!("CARGO_MANIFEST_DIR")` and resolve from there.
fn firmware_dir(manifest_dir: &str) -> PathBuf {
    // All firmware sources live in rp2040/tests/firmware/
    let manifest = Path::new(manifest_dir);
    // Walk up to workspace root if needed
    let candidates = [
        manifest.join("tests/firmware"),           // rp2040 crate
        manifest.join("../rp2040/tests/firmware"), // sibling crates (rp-pico, xiao-rp2040, web)
    ];
    for c in &candidates {
        if c.join("minimal.ld").exists() {
            return c.to_path_buf();
        }
    }
    // Fallback
    candidates[0].clone()
}

fn has_tool(name: &str) -> bool {
    Command::new(name).arg("--version").output().is_ok()
}

/// Build an assembly-only firmware ELF (.s → .o → .elf).
pub fn build_asm(manifest_dir: &str, name: &str) -> Option<Vec<u8>> {
    let dir = firmware_dir(manifest_dir);
    let src = dir.join(format!("{name}.s"));
    let obj = dir.join(format!("{name}.o"));
    let elf = dir.join(format!("{name}.elf"));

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
    let c_src = dir.join(format!("{name}.c"));
    let s_src = dir.join(format!("{name}_startup.s"));
    let c_obj = dir.join(format!("{name}.o"));
    let s_obj = dir.join(format!("{name}_startup.o"));
    let elf = dir.join(format!("{name}.elf"));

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
        manifest.join("tests/firmware"),               // atmega328p crate
        manifest.join("../atmega328p/tests/firmware"), // sibling crates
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
    let src = dir.join(format!("{name}.S"));
    let elf = dir.join(format!("{name}.elf"));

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
    if !probe.map_or(false, |s| s.success()) {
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

/// Resolve the firmware-rs project directory.
fn firmware_rs_dir(manifest_dir: &str) -> PathBuf {
    let manifest = Path::new(manifest_dir);
    let candidates = [
        manifest.join("tests/firmware-rs"),           // rp2040 crate
        manifest.join("../rp2040/tests/firmware-rs"), // sibling crates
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
