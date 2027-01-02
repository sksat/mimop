//! Firmware build utilities for tests and benchmarks.
//!
//! Builds assembly and C firmware ELFs using ARM and AVR toolchains.
//!
//! Contract of every assembly / C helper (ARM and AVR):
//!
//! * Toolchain **absent** (a required binary is not on `PATH`, or a
//!   required multilib is not installed) → `None` locally; with
//!   `MIMOP_REQUIRE_FIRMWARE=1`, the shared toolchain helper panics.
//! * Toolchain **present but the build fails** (compile, assemble or link
//!   error) → **panic** with the failing command and the tool's stderr. A
//!   broken firmware source must fail the test, never silently pass as a
//!   skip.

use crate::toolchain::require_toolchain_or_skip;
use std::path::{Path, PathBuf};
use std::process::Command;

/// UF2 family of Secure Arm images for the RP2350 (§5.5.3).
pub const UF2_RP2350_ARM_S: u32 = 0xe48b_ff59;
/// UF2 family of RISC-V images for the RP2350 (§5.5.3).
pub const UF2_RP2350_RISCV: u32 = 0xe48b_ff5a;

/// Convert flash PT_LOAD data to RP2040-family UF2 blocks.
pub fn elf_to_uf2(elf_data: &[u8]) -> Result<Vec<u8>, String> {
    elf_to_uf2_family(elf_data, 0xe48b_ff56)
}

/// Convert flash PT_LOAD data to UF2 blocks. Each block holds one aligned flash page, which is
/// the only form that the boot ROMs accept (RP2040 §2.8.5.3, RP2350 §5.5.2).
pub fn elf_to_uf2_family(elf_data: &[u8], family: u32) -> Result<Vec<u8>, String> {
    use object::LittleEndian;
    use object::elf::{FileHeader32, PT_LOAD};
    use object::read::elf::{FileHeader, ProgramHeader};

    let header = FileHeader32::<LittleEndian>::parse(elf_data).map_err(|e| e.to_string())?;
    let segments = header
        .program_headers(LittleEndian, elf_data)
        .map_err(|e| e.to_string())?;
    let mut payloads = std::collections::BTreeMap::new();
    for segment in segments {
        if segment.p_type(LittleEndian) != PT_LOAD || segment.p_filesz(LittleEndian) == 0 {
            continue;
        }
        let addr = segment.p_paddr(LittleEndian);
        let size = segment.p_filesz(LittleEndian) as usize;
        let end = addr as u64 + size as u64;
        if !(0x1000_0000..0x1020_0000).contains(&addr) || end > 0x1020_0000 {
            continue;
        }
        let offset = segment.p_offset(LittleEndian) as usize;
        let data = elf_data
            .get(offset..offset + size)
            .ok_or("ELF segment exceeds file")?;
        for (address, byte) in (addr..).zip(data) {
            let page = payloads.entry(address & !255).or_insert([0xff; 256]);
            page[(address & 255) as usize] = *byte;
        }
    }
    if payloads.is_empty() {
        return Err("rom-flash requires a flash-range payload".into());
    }
    let count = payloads.len() as u32;
    let mut uf2 = Vec::with_capacity(payloads.len() * 512);
    for (index, (addr, payload)) in payloads.into_iter().enumerate() {
        let mut block = [0u8; 512];
        for (offset, word) in [
            (0, 0x0a32_4655u32),
            (4, 0x9e5d_5157),
            (8, 0x2000),
            (12, addr),
            (16, 256),
            (20, index as u32),
            (24, count),
            (28, family),
            (508, 0x0ab1_6f30),
        ] {
            block[offset..offset + 4].copy_from_slice(&word.to_le_bytes());
        }
        block[32..288].copy_from_slice(&payload);
        uf2.extend_from_slice(&block);
    }
    Ok(uf2)
}

/// Default firmware source directory relative to the workspace root.
/// Callers should pass `env!("CARGO_MANIFEST_DIR")` and resolve from there.
fn firmware_dir(manifest_dir: &str) -> PathBuf {
    let manifest = Path::new(manifest_dir);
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

/// Build a Nucleo-F411RE Cortex-M4 assembly ELF with its flash/SRAM script.
/// Missing ARM GCC/binutils skip locally; a present but failing toolchain panics.
pub fn build_m4_asm(manifest_dir: &str, name: &str) -> Option<Vec<u8>> {
    build_stm32_asm(manifest_dir, name, "nucleo-f411re", "f411.ld", "cortex-m4")
}

/// Build a Cortex-M4 assembly ELF with a fixture's linker script.
pub fn build_m4_asm_with_script(manifest_dir: &str, name: &str, script: &str) -> Option<Vec<u8>> {
    build_stm32_asm(manifest_dir, name, "nucleo-f411re", script, "cortex-m4")
}

/// Build for the F446 memory map, including shared Nucleo-64 sources.
pub fn build_f446_asm(manifest_dir: &str, name: &str) -> Option<Vec<u8>> {
    build_stm32_asm(manifest_dir, name, "nucleo-f446re", "f446.ld", "cortex-m4")
}

/// Build a Blue Pill Cortex-M3 assembly ELF with its flash/SRAM script.
pub fn build_m3_asm(manifest_dir: &str, name: &str) -> Option<Vec<u8>> {
    build_stm32_asm(manifest_dir, name, "blue-pill", "f103.ld", "cortex-m3")
}

/// Assemble an STM32L476RG fixture with the board's memory layout.
pub fn build_l476_asm(manifest_dir: &str, name: &str) -> Option<Vec<u8>> {
    build_stm32_asm(manifest_dir, name, "nucleo-l476rg", "l476.ld", "cortex-m4")
}

/// Shared Nucleo-H743ZI2 and Nucleo-H753ZI hard-float Cortex-M7 fixtures.
pub fn build_h743_asm(manifest_dir: &str, name: &str) -> Option<Vec<u8>> {
    build_stm32_asm(manifest_dir, name, "nucleo-h743zi2", "h743.ld", "cortex-m7")
}

pub use build_h743_asm as build_h753_asm;

pub fn build_h743_eth_ping() -> Option<Vec<u8>> {
    build_h743_eth_ping_with_flags(&[])
}

pub fn build_h743_eth_ping_with_flags(flags: &[&str]) -> Option<Vec<u8>> {
    if !require_tools(&["arm-none-eabi-gcc"]) {
        return None;
    }
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../board/nucleo-h743zi2/tests/firmware");
    let out = build_scratch_dir();
    let elf = out.join("eth_ping.elf");
    run_step(
        Command::new("arm-none-eabi-gcc")
            .current_dir(dir)
            .args(flags)
            .args([
                "-mcpu=cortex-m7",
                "-mthumb",
                "-nostdlib",
                "-ffreestanding",
                "-Os",
                "-Wl,--build-id=none",
                "-Th743.ld",
                "eth_ping.c",
                "-o",
            ])
            .arg(&elf),
    );
    Some(read_elf(&elf))
}

/// Build C for the RP2040 that starts at `reset_handler` and uses `pico.h` of the CLI tests.
/// `source` is relative to the workspace.
pub fn build_rp2040_c(source: &str, flags: &[&str]) -> Option<Vec<u8>> {
    if !require_tools(&["arm-none-eabi-gcc"]) {
        return None;
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let out = build_scratch_dir();
    let elf = out.join("firmware.elf");
    run_step(
        Command::new("arm-none-eabi-gcc")
            .current_dir(root)
            .args(["-mcpu=cortex-m0plus", "-mthumb", "-nostdlib"])
            .args([
                "-ffreestanding",
                "-Os",
                "-fno-jump-tables",
                "-Wl,--build-id=none",
            ])
            .arg("-Tsoc/rp2040/tests/firmware/minimal.ld")
            .arg("-Icli/tests/fixtures/scenario")
            .args(flags)
            .args(["cli/tests/fixtures/scenario/_startup.s", source, "-o"])
            .arg(&elf),
    );
    Some(read_elf(&elf))
}

fn build_stm32_asm(
    manifest_dir: &str,
    name: &str,
    board: &str,
    script: &str,
    cpu: &str,
) -> Option<Vec<u8>> {
    build_stm32_source(manifest_dir, name, board, script, cpu, "s")
}

/// Build freestanding C with the same memory map as the Nucleo assembly fixtures.
pub fn build_m4_c(manifest_dir: &str, name: &str) -> Option<Vec<u8>> {
    build_stm32_source(
        manifest_dir,
        name,
        "nucleo-f411re",
        "f411.ld",
        "cortex-m4",
        "c",
    )
}

fn build_stm32_source(
    manifest_dir: &str,
    name: &str,
    board: &str,
    script: &str,
    cpu: &str,
    extension: &str,
) -> Option<Vec<u8>> {
    if !require_tools(&["arm-none-eabi-gcc", "arm-none-eabi-as", "arm-none-eabi-ld"]) {
        return None;
    }
    let manifest = Path::new(manifest_dir);
    let candidates = [
        manifest.join("tests/firmware"),
        manifest
            .join("../../board")
            .join(board)
            .join("tests/firmware"),
        manifest.join("../board").join(board).join("tests/firmware"),
    ];
    let dir = candidates
        .iter()
        .find(|p| p.join(script).exists())
        .unwrap_or(&candidates[0]);
    let out = build_scratch_dir();
    let elf = out.join(format!("{name}.elf"));
    run_step(
        Command::new("arm-none-eabi-gcc")
            .arg(format!("-mcpu={cpu}"))
            .args(if cpu == "cortex-m7" {
                &["-mfpu=fpv5-d16", "-mfloat-abi=hard"][..]
            } else {
                &[]
            })
            .arg(format!("-Wa,-I,{}", dir.display()))
            .args(["-mthumb", "-nostdlib", "-Wl,--build-id=none"])
            .arg(format!("-Wl,-T,{}", dir.join(script).display()))
            .args(if extension == "c" {
                &["-ffreestanding", "-Os"][..]
            } else {
                &[]
            })
            .arg(dir.join(format!("{name}.{extension}")))
            .arg("-o")
            .arg(&elf),
    );
    Some(read_elf(&elf))
}

/// Missing ARM GCC/binutils skip locally; a present but failing toolchain panics.
pub fn build_m0plus_asm(manifest_dir: &str, name: &str) -> Option<Vec<u8>> {
    if !require_tools(&["arm-none-eabi-gcc", "arm-none-eabi-as", "arm-none-eabi-ld"]) {
        return None;
    }
    let manifest = Path::new(manifest_dir);
    let candidates = [
        manifest.join("tests/firmware"),
        manifest.join("../../board/nucleo-g071rb/tests/firmware"),
        manifest.join("../board/nucleo-g071rb/tests/firmware"),
    ];
    let dir = candidates
        .iter()
        .find(|p| p.join("g071.ld").exists())
        .unwrap_or(&candidates[0]);
    let out = build_scratch_dir();
    let elf = out.join(format!("{name}.elf"));
    run_step(
        Command::new("arm-none-eabi-gcc")
            .args([
                "-mcpu=cortex-m0plus",
                "-mthumb",
                "-nostdlib",
                "-Wl,--build-id=none",
            ])
            .arg(format!("-Wa,-I,{}", dir.display()))
            .arg(format!("-Wl,-T,{}", dir.join("g071.ld").display()))
            .arg(dir.join(format!("{name}.s")))
            .arg("-o")
            .arg(&elf),
    );
    Some(read_elf(&elf))
}

/// ELFs built from the unmodified pico-sdk RP2350 examples.
pub struct SdkElfs {
    pub hello_gpio_irq: Vec<u8>,
    pub hello_serial: Vec<u8>,
    pub blink: Vec<u8>,
    pub flash_program: Vec<u8>,
    pub hello_timer: Vec<u8>,
    pub hello_watchdog: Vec<u8>,
    pub uart_advanced: Vec<u8>,
    pub hello_adc: Vec<u8>,
    pub onboard_temperature: Vec<u8>,
    pub hello_dma: Vec<u8>,
    pub sniff_crc: Vec<u8>,
    pub control_blocks: Vec<u8>,
    pub channel_irq: Vec<u8>,
    pub pwm_dma_fade: Vec<u8>,
    pub pwm_led_fade: Vec<u8>,
}

/// Expected UART lines from the stock pico-sdk 2.3.1 examples.
pub const PICO_SDK_HELLO_SERIAL_LINE: &[u8] = b"Hello, world!\r\n";
pub const PICO_SDK_HELLO_TIMER_PREFIX: &[u8] = b"Hello Timer!\r\n";

/// Build pico-sdk 2.3.1 examples in a persistent CMake tree keyed by the
/// canonical SDK and source paths. This cache intentionally persists so
/// later test binaries can reuse it. Builds are locked across test processes;
/// later calls reuse CMake's incremental build. Missing or incompatible SDK
/// or toolchain returns `None` locally, or panics with
/// `MIMOP_REQUIRE_FIRMWARE=1`. A build failure always panics.
pub fn build_pico_sdk_rp2350(manifest_dir: &str) -> Option<SdkElfs> {
    build_pico_sdk_examples(manifest_dir, false)
}

/// Build the same stock SDK examples for Pico, including its selected boot2.
pub fn build_pico_sdk_rp2040(manifest_dir: &str) -> Option<SdkElfs> {
    build_pico_sdk_examples(manifest_dir, true)
}

fn build_pico_sdk_examples(manifest_dir: &str, rp2040: bool) -> Option<SdkElfs> {
    let board = if rp2040 { "pico" } else { "pico2" };
    build_sdk_targets(manifest_dir, "firmware-sdk", board, &[], |out| SdkElfs {
        hello_gpio_irq: read_elf(&out.join("hello_gpio_irq.elf")),
        hello_serial: read_elf(&out.join("hello_serial.elf")),
        blink: read_elf(&out.join("blink.elf")),
        flash_program: read_elf(&out.join("flash_program.elf")),
        hello_timer: read_elf(&out.join("hello_timer.elf")),
        hello_watchdog: read_elf(&out.join("hello_watchdog.elf")),
        uart_advanced: read_elf(&out.join("uart_advanced.elf")),
        hello_adc: read_elf(&out.join("hello_adc.elf")),
        onboard_temperature: read_elf(&out.join("onboard_temperature.elf")),
        hello_dma: read_elf(&out.join("hello_dma.elf")),
        sniff_crc: read_elf(&out.join("sniff_crc.elf")),
        control_blocks: read_elf(&out.join("control_blocks.elf")),
        channel_irq: read_elf(&out.join("channel_irq.elf")),
        pwm_dma_fade: read_elf(&out.join("pwm_dma_fade.elf")),
        pwm_led_fade: read_elf(&out.join("pwm_led_fade.elf")),
    })
}

pub struct UsbElfs {
    pub hello: Vec<u8>,
    pub dual_ports: Vec<u8>,
}

pub fn build_rp2040_usb(manifest_dir: &str) -> Option<UsbElfs> {
    build_usb(manifest_dir, "pico")
}

pub fn build_rp2350_usb(manifest_dir: &str) -> Option<UsbElfs> {
    build_usb(manifest_dir, "pico2")
}

pub fn build_usb_fixture(manifest_dir: &str, board: &str, name: &str) -> Option<Vec<u8>> {
    build_sdk_targets(manifest_dir, "firmware-usb", board, &[name], |out| {
        read_elf(&out.join(format!("{name}.elf")))
    })
}

fn build_usb(manifest_dir: &str, board: &str) -> Option<UsbElfs> {
    build_sdk_targets(manifest_dir, "firmware-usb", board, &[], |out| UsbElfs {
        hello: read_elf(&out.join("hello_usb.elf")),
        dual_ports: read_elf(&out.join("cdc_dual_ports.elf")),
    })
}

/// Build a single SDK fixture with its board-specific SDK headers.
pub use build_sdk_fixture as build_rp2350_pio;

pub fn build_sdk_fixture(manifest_dir: &str, board: &str, target: &str) -> Option<Vec<u8>> {
    build_sdk_targets(manifest_dir, "firmware-sdk", board, &[target], |out| {
        read_elf(&out.join(format!("{target}.elf")))
    })
}

fn build_sdk_targets<T>(
    manifest_dir: &str,
    project: &str,
    board: &str,
    targets: &[&str],
    read: impl FnOnce(&Path) -> T,
) -> Option<T> {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let sdk = pico_sdk_path();
    let examples = workspace.join("third_party/pico-examples");
    let sdk = require_pico_sdk(&sdk)?;
    if project == "firmware-usb"
        && targets != ["dev_lowlevel"]
        && !sdk
            .join("lib/tinyusb/examples/device/cdc_dual_ports/src/main.c")
            .exists()
    {
        require_toolchain_or_skip(
            "Missing third_party/pico-sdk/lib/tinyusb. Run git -C third_party/pico-sdk submodule update --init --depth 1 lib/tinyusb",
        );
        return None;
    }
    if !examples.join("hello_world/serial/hello_serial.c").exists() {
        require_toolchain_or_skip(
            "pico-examples submodule not initialised; run \
             `git submodule update --init third_party/pico-examples`",
        );
        return None;
    }
    if !require_tools(&["cmake", "arm-none-eabi-gcc"]) {
        return None;
    }
    let manifest = Path::new(manifest_dir);
    let candidates = [
        manifest.join("tests").join(project),
        workspace.join("soc/rp2040/tests").join(project),
        manifest.join("../../soc/rp2350/tests/firmware-sdk"),
        manifest.join("../soc/rp2350/tests/firmware-sdk"),
    ];
    let dir = candidates
        .iter()
        .find(|path| path.join("CMakeLists.txt").exists())
        .unwrap_or(&candidates[0]);
    let dir = std::fs::canonicalize(dir).unwrap();
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    sdk.hash(&mut hasher);
    dir.hash(&mut hasher);
    let platform = if board == "pico" {
        "rp2040"
    } else {
        "rp2350-arm-s"
    };
    let cache_key = match board {
        "pico" => "rp2040",
        "pico2" => "rp2350",
        other => other,
    };
    let out = std::env::temp_dir().join(format!(
        "mimop-pico-sdk-{cache_key}-{:016x}",
        hasher.finish()
    ));
    std::fs::create_dir_all(&out).unwrap();
    let lock = std::fs::File::create(out.join("build.lock")).unwrap();
    lock.lock().unwrap();
    let cache = out.join("CMakeCache.txt");
    if cache.exists() {
        let text = std::fs::read_to_string(&cache).unwrap();
        let cached_sdk = text
            .lines()
            .find_map(|line| line.strip_prefix("PICO_SDK_PATH:PATH="));
        if cached_sdk != Some(sdk.to_str().unwrap()) {
            for entry in std::fs::read_dir(&out).unwrap() {
                let path = entry.unwrap().path();
                if path.file_name().unwrap() == "build.lock" {
                    continue;
                }
                if path.is_dir() {
                    std::fs::remove_dir_all(path).unwrap();
                } else {
                    std::fs::remove_file(path).unwrap();
                }
            }
        }
    }
    if !cache.exists() || !targets.is_empty() {
        run_step(
            Command::new("cmake")
                .arg("-S")
                .arg(&dir)
                .arg("-B")
                .arg(&out)
                .arg(format!("-DPICO_PLATFORM={platform}"))
                .arg(format!("-DPICO_BOARD={board}"))
                .args(["-DPICO_NO_PICOTOOL=1", "-DCMAKE_BUILD_TYPE=Release"])
                .env("PICO_SDK_PATH", &sdk),
        );
    }
    let jobs = std::env::var("MIMOP_FW_JOBS").unwrap_or_else(|_| "3".into());
    let mut build = Command::new("cmake");
    build.arg("--build").arg(&out).args(["-j", &jobs]);
    if !targets.is_empty() {
        build.arg("--target").args(targets);
    }
    run_step(
        // A rebuild can re-run CMake's configure step (sources changed since
        // the cached build), and CMakeLists.txt reads PICO_SDK_PATH from the
        // environment, so the build step needs it as much as configure does.
        build.env("PICO_SDK_PATH", &sdk),
    );
    Some(read(&out))
}

fn pinned_pico_sdk_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("third_party/pico-sdk")
}

fn pico_sdk_path() -> PathBuf {
    std::env::var_os("PICO_SDK_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(pinned_pico_sdk_path)
}

fn pico_sdk_version_error(sdk: &Path) -> Option<String> {
    let version_text = std::fs::read_to_string(sdk.join("pico_sdk_version.cmake")).ok();
    pico_sdk_version_text_error(version_text.as_deref(), sdk)
}

fn pico_sdk_version_text_error(version_text: Option<&str>, sdk: &Path) -> Option<String> {
    const FIX: &str = "(run `git submodule update --init third_party/pico-sdk`)";
    let Some(version_text) = version_text else {
        return Some(format!(
            "pico-sdk submodule not initialised at {} {FIX}",
            sdk.display()
        ));
    };
    let version = pico_sdk_version(version_text);
    if version.as_deref() != Some("2.3.1") {
        return Some(format!(
            "pico-sdk version {} found at {}; need 2.3.1 {FIX}",
            version.as_deref().unwrap_or("unknown"),
            sdk.display()
        ));
    }
    None
}

fn require_pico_sdk(sdk: &Path) -> Option<PathBuf> {
    if let Some(reason) = pico_sdk_version_error(sdk) {
        require_toolchain_or_skip(&reason);
        return None;
    }
    Some(canonical(sdk))
}

fn pico_sdk_version(text: &str) -> Option<String> {
    let mut parts = [None, None, None, None];
    for line in text.lines() {
        let line = line.trim();
        let Some(inner) = line.strip_prefix("set(PICO_SDK_VERSION_") else {
            continue;
        };
        let Some((key, value)) = inner.split_once(char::is_whitespace) else {
            continue;
        };
        let value = value.trim().strip_suffix(')')?.trim().trim_matches('"');
        let index = match key {
            "MAJOR" => 0,
            "MINOR" => 1,
            "REVISION" => 2,
            "PRE_RELEASE_ID" => 3,
            _ => continue,
        };
        parts[index] = Some(value);
    }
    Some(format!(
        "{}.{}.{}{}",
        parts[0]?,
        parts[1]?,
        parts[2]?,
        parts[3].map_or(String::new(), |value| format!("-{value}"))
    ))
}

#[cfg(test)]
mod sdk_version_tests {
    use super::{pico_sdk_version, pico_sdk_version_error, pico_sdk_version_text_error};
    use std::path::Path;

    #[test]
    fn missing_sdk_is_unavailable() {
        assert!(pico_sdk_version_error(Path::new("/nonexistent/mimop-pico-sdk")).is_some());
    }

    #[test]
    fn version_mismatch_suggests_submodule_update() {
        let error = pico_sdk_version_text_error(
            Some("set(PICO_SDK_VERSION_MAJOR 1)\nset(PICO_SDK_VERSION_MINOR 0)\nset(PICO_SDK_VERSION_REVISION 0)\n"),
            Path::new("/sdk"),
        )
        .unwrap();
        assert!(error.ends_with("(run `git submodule update --init third_party/pico-sdk`)"));
    }

    #[test]
    fn parses_release_and_ignores_commented_prerelease() {
        let text = "set(PICO_SDK_VERSION_MAJOR 2)\n set(PICO_SDK_VERSION_MINOR 3)\nset(PICO_SDK_VERSION_REVISION 1)\n# set(PICO_SDK_VERSION_PRE_RELEASE_ID develop)";
        assert_eq!(pico_sdk_version(text).as_deref(), Some("2.3.1"));
        assert_eq!(
            pico_sdk_version(&format!("{text}\nset(PICO_SDK_VERSION_PRE_RELEASE_ID rc1)"))
                .as_deref(),
            Some("2.3.1-rc1")
        );
        assert_eq!(
            pico_sdk_version(&format!(
                "{text}\nset(PICO_SDK_VERSION_PRE_RELEASE_ID \"\")"
            ))
            .as_deref(),
            Some("2.3.1-")
        );
        assert_eq!(pico_sdk_version("set(PICO_SDK_VERSION_MAJOR 2)"), None);
    }
}

fn has_tool(name: &str) -> bool {
    Command::new(name).arg("--version").output().is_ok()
}

fn has_tools(names: &[&str]) -> bool {
    names.iter().all(|n| has_tool(n))
}

pub fn require_tools(names: &[&str]) -> bool {
    for &name in names {
        if !has_tool(name) {
            require_toolchain_or_skip(&format!("missing {name}"));
            return false;
        }
    }
    true
}

/// Target flags of the hard-float FPv5-SP-D16 Cortex-M33 multilib.
const M33_HARDFP_FLAGS: [&str; 5] = [
    "-mcpu=cortex-m33",
    "-mthumb",
    "-mfloat-abi=hard",
    "-mfpu=fpv5-sp-d16",
    "-mfp16-format=ieee",
];

/// `arm-none-eabi-gcc` is installed *and* ships the hard-float
/// `v8-m.main+fp/hard` multilib [`build_m33_c_hardfp`] links against.
///
/// Without a matching multilib gcc silently falls back to the default
/// (soft-float) one, whose `libgcc.a` then fails to link against
/// hard-float objects; that is a missing toolchain component, not a
/// broken source, so it must be detected before the build.
fn has_hardfp_multilib() -> bool {
    // The GCC driver assembles and links through binutils.
    if !has_tools(&["arm-none-eabi-gcc", "arm-none-eabi-as", "arm-none-eabi-ld"]) {
        return false;
    }
    let Ok(out) = Command::new("arm-none-eabi-gcc")
        .args(M33_HARDFP_FLAGS)
        .arg("-print-multi-directory")
        .output()
    else {
        return false;
    };
    let dir = String::from_utf8_lossy(&out.stdout).trim().to_string();
    out.status.success() && !dir.is_empty() && dir != "."
}

/// Run one toolchain step. A tool that cannot be spawned or exits with a
/// failure status panics with the command line and its stdout / stderr
/// (the callers have already established that the toolchain is present).
#[track_caller]
fn run_step(cmd: &mut Command) {
    let out = cmd
        .output()
        .unwrap_or_else(|e| panic!("firmware build: failed to run {cmd:?}: {e}"));
    if !out.status.success() {
        panic!(
            "firmware build failed ({}): {cmd:?}\n--- stderr ---\n{}--- stdout ---\n{}",
            out.status,
            String::from_utf8_lossy(&out.stderr),
            String::from_utf8_lossy(&out.stdout),
        );
    }
}

#[track_caller]
fn read_elf(elf: &Path) -> Vec<u8> {
    std::fs::read(elf).unwrap_or_else(|e| panic!("failed to read built ELF {elf:?}: {e}"))
}

/// Per-invocation scratch directory for build artifacts (.o / .elf).
///
/// Artifacts used to be written next to the sources in `tests/firmware/`,
/// which races when multiple test *binaries* build the same firmware
/// concurrently under one `cargo test` run (observed as flaky E2E
/// failures: one binary reads a half-written ELF). A unique
/// scratch dir makes every build independent.
fn build_scratch_dir() -> crate::scratch::ScratchDir {
    crate::scratch::ScratchDir::new("fw")
}

/// Build a Cortex-M33 C firmware ELF with a separate startup assembly.
///
/// Expects `{name}.c` and `{name}_startup.s` in the M33 firmware directory.
/// Compiles with `-mcpu=cortex-m33 -mthumb -O2 -nostdlib -ffreestanding` to
/// exercise realistic GCC code generation. Returns `None` if the toolchain
/// is not available; panics if it is and the build fails.
pub fn build_m33_c(manifest_dir: &str, name: &str) -> Option<Vec<u8>> {
    if !require_tools(&["arm-none-eabi-gcc", "arm-none-eabi-as", "arm-none-eabi-ld"]) {
        return None;
    }
    let dir = m33_firmware_dir(manifest_dir);
    let out = build_scratch_dir();
    let c_src = dir.join(format!("{name}.c"));
    let s_src = dir.join(format!("{name}_startup.s"));
    let c_obj = out.join(format!("{name}.o"));
    let s_obj = out.join(format!("{name}_startup.o"));
    let elf = out.join(format!("{name}.elf"));

    run_step(
        Command::new("arm-none-eabi-gcc")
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
            .arg(&c_obj),
    );
    run_step(
        Command::new("arm-none-eabi-as")
            .args(["-mcpu=cortex-m33", "-mthumb"])
            .arg(&s_src)
            .arg("-o")
            .arg(&s_obj),
    );
    run_step(
        Command::new("arm-none-eabi-ld")
            .arg("-T")
            .arg(dir.join("minimal.ld"))
            .arg(&s_obj)
            .arg(&c_obj)
            .arg("-o")
            .arg(&elf),
    );
    Some(read_elf(&elf))
}

/// Build a Cortex-M33 C firmware ELF for the hard-float FPv5-SP-D16 ABI.
///
/// Like [`build_m33_c`] (`{name}.c` + `{name}_startup.s`, `-O2`,
/// freestanding), but compiled with `-mfloat-abi=hard -mfpu=fpv5-sp-d16
/// -mfp16-format=ieee -fno-math-errno` so GCC emits the FPv5 instructions
/// (VRINT*, VSEL, VMAXNM, fixed-point / half-precision VCVT, VPUSH/VPOP,
/// ...), and linked through the GCC driver against the matching hard-float
/// `libgcc` (soft-float double helpers). The startup file must enable
/// CPACR.CP10/CP11. Returns `None` if the toolchain or its hard-float
/// multilib is not available; panics if they are and the build fails.
pub fn build_m33_c_hardfp(manifest_dir: &str, name: &str) -> Option<Vec<u8>> {
    build_m33_c_hardfp_with_libs(manifest_dir, name, &[])
}

/// [`build_m33_c_hardfp`] plus extra link libraries (e.g. `["-lm"]` for
/// newlib's `<fenv.h>` functions, which on this multilib are FPSCR
/// VMRS/VMSR sequences), linked before `libgcc`.
pub fn build_m33_c_hardfp_with_libs(
    manifest_dir: &str,
    name: &str,
    libs: &[&str],
) -> Option<Vec<u8>> {
    if !require_tools(&["arm-none-eabi-gcc", "arm-none-eabi-as", "arm-none-eabi-ld"]) {
        return None;
    }
    if !has_hardfp_multilib() {
        require_toolchain_or_skip(
            "missing ARM hard-float multilib (arm-none-eabi-gcc v8-m.main+fp/hard)",
        );
        return None;
    }
    let dir = m33_firmware_dir(manifest_dir);
    let out = build_scratch_dir();
    let c_src = dir.join(format!("{name}.c"));
    let s_src = dir.join(format!("{name}_startup.s"));
    let c_obj = out.join(format!("{name}.o"));
    let s_obj = out.join(format!("{name}_startup.o"));
    let elf = out.join(format!("{name}.elf"));

    run_step(
        Command::new("arm-none-eabi-gcc")
            .args(M33_HARDFP_FLAGS)
            .args(["-O2", "-ffreestanding", "-fno-math-errno", "-c"])
            .arg(&c_src)
            .arg("-o")
            .arg(&c_obj),
    );
    run_step(
        Command::new("arm-none-eabi-gcc")
            .args(M33_HARDFP_FLAGS)
            .arg("-c")
            .arg(&s_src)
            .arg("-o")
            .arg(&s_obj),
    );
    run_step(
        Command::new("arm-none-eabi-gcc")
            .args(M33_HARDFP_FLAGS)
            .args(["-nostdlib", "-T"])
            .arg(dir.join("minimal.ld"))
            .arg(&s_obj)
            .arg(&c_obj)
            .args(libs)
            .arg("-lgcc")
            .arg("-o")
            .arg(&elf),
    );
    Some(read_elf(&elf))
}

/// Build a Cortex-M33 assembly firmware ELF (.s → .o → .elf).
///
/// Uses `arm-none-eabi-as -mcpu=cortex-m33 -mthumb` (with the firmware
/// directory on the `.include` path) and the linker script at
/// `soc/rp2350/tests/firmware/minimal.ld`.
/// Returns `None` if the toolchain is not available, allowing callers to
/// skip gracefully; panics if it is and the build fails.
pub fn build_m33_asm(manifest_dir: &str, name: &str) -> Option<Vec<u8>> {
    build_m33_asm_with(manifest_dir, name, &[], "minimal.ld")
}

/// [`build_m33_asm`] with another linker script of the firmware directory, and with absolute
/// symbols for conditional assembly, such as `"WORKAROUND=1"`.
pub fn build_m33_asm_with(
    manifest_dir: &str,
    name: &str,
    symbols: &[&str],
    script: &str,
) -> Option<Vec<u8>> {
    if !require_tools(&["arm-none-eabi-as", "arm-none-eabi-ld"]) {
        return None;
    }
    let dir = m33_firmware_dir(manifest_dir);
    let out = build_scratch_dir();
    let src = dir.join(format!("{name}.s"));
    let obj = out.join(format!("{name}.o"));
    let elf = out.join(format!("{name}.elf"));

    run_step(
        Command::new("arm-none-eabi-as")
            .args(["-mcpu=cortex-m33", "-mthumb"])
            .args(symbols.iter().flat_map(|symbol| ["--defsym", symbol]))
            .arg("-I")
            .arg(&dir)
            .arg("-I")
            .arg(dir.join("../../../rp-common/tests/firmware"))
            .arg(&src)
            .arg("-o")
            .arg(&obj),
    );
    run_step(
        Command::new("arm-none-eabi-ld")
            .arg("-T")
            .arg(dir.join(script))
            .arg(&obj)
            .arg("-o")
            .arg(&elf),
    );
    Some(read_elf(&elf))
}

/// Build an assembly-only Cortex-M0+ firmware ELF (.s → .o → .elf).
/// Returns `None` if the toolchain is not available; panics if it is and
/// the build fails.
pub fn build_asm(manifest_dir: &str, name: &str) -> Option<Vec<u8>> {
    build_asm_with(manifest_dir, name, &[])
}

/// [`build_asm`] with absolute symbols for conditional assembly, such as `"WORKAROUND=1"`.
pub fn build_asm_with(manifest_dir: &str, name: &str, symbols: &[&str]) -> Option<Vec<u8>> {
    if !require_tools(&["arm-none-eabi-as", "arm-none-eabi-ld"]) {
        return None;
    }
    let dir = firmware_dir(manifest_dir);
    let out = build_scratch_dir();
    let src = dir.join(format!("{name}.s"));
    let obj = out.join(format!("{name}.o"));
    let elf = out.join(format!("{name}.elf"));

    run_step(
        Command::new("arm-none-eabi-as")
            .args(["-mcpu=cortex-m0plus", "-mthumb"])
            .args(symbols.iter().flat_map(|symbol| ["--defsym", symbol]))
            .arg("-I")
            .arg(&dir)
            .arg("-I")
            .arg(dir.join("../../../rp-common/tests/firmware"))
            .arg(&src)
            .arg("-o")
            .arg(&obj),
    );
    run_step(
        Command::new("arm-none-eabi-ld")
            .arg("-T")
            .arg(dir.join("minimal.ld"))
            .arg(&obj)
            .arg("-o")
            .arg(&elf),
    );
    Some(read_elf(&elf))
}

/// Build a Cortex-M0+ C firmware ELF with a separate startup assembly file.
/// Expects `{name}_startup.s` and `{name}.c` in the firmware directory.
/// Returns `None` if the toolchain is not available; panics if it is and
/// the build fails.
pub fn build_c(manifest_dir: &str, name: &str) -> Option<Vec<u8>> {
    if !require_tools(&["arm-none-eabi-gcc", "arm-none-eabi-as", "arm-none-eabi-ld"]) {
        return None;
    }
    let dir = firmware_dir(manifest_dir);
    let out = build_scratch_dir();
    let c_src = dir.join(format!("{name}.c"));
    let s_src = dir.join(format!("{name}_startup.s"));
    let c_obj = out.join(format!("{name}.o"));
    let s_obj = out.join(format!("{name}_startup.o"));
    let elf = out.join(format!("{name}.elf"));

    run_step(
        Command::new("arm-none-eabi-gcc")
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
            .arg(&c_obj),
    );
    run_step(
        Command::new("arm-none-eabi-as")
            .args(["-mcpu=cortex-m0plus", "-mthumb"])
            .arg(&s_src)
            .arg("-o")
            .arg(&s_obj),
    );
    run_step(
        Command::new("arm-none-eabi-ld")
            .arg("-T")
            .arg(dir.join("minimal.ld"))
            .arg(&s_obj)
            .arg(&c_obj)
            .arg("-o")
            .arg(&elf),
    );
    Some(read_elf(&elf))
}

/// RP platform for a freestanding build against the pinned pico-sdk.
#[derive(Clone, Copy)]
pub enum PicoSdkPlatform {
    Rp2040,
    Rp2350,
}

/// The caller supplies startup and linker inputs so SDK operations can run
/// without the SDK runtime.
pub struct PicoSdkProject<'a> {
    pub platform: PicoSdkPlatform,
    pub sources: &'a [&'a Path],
    pub linker_script: &'a Path,
    /// Symbol retaining the vector table under section garbage collection.
    pub root_symbol: &'a str,
}

const PICO_SDK_COMMON_INCLUDES: &[&str] = &[
    "src/common/hardware_claim/include",
    "src/common/pico_base_headers/include",
    "src/common/pico_sync/include",
    "src/common/pico_time/include",
    "src/rp2_common/hardware_base/include",
    "src/rp2_common/pico_double/include",
    "src/rp2_common/pico_float/include",
    "src/rp2_common/hardware_dcp/include",
    "src/rp2_common/hardware_gpio/include",
    "src/rp2_common/hardware_irq/include",
    "src/rp2_common/hardware_rcp/include",
    "src/rp2_common/hardware_sync/include",
    "src/rp2_common/hardware_sync_spin_lock/include",
    "src/rp2_common/hardware_timer/include",
    "src/rp2_common/pico_multicore/include",
    "src/rp2_common/pico_platform_common/include",
    "src/rp2_common/pico_platform_compiler/include",
    "src/rp2_common/pico_platform_panic/include",
    "src/rp2_common/pico_platform_sections/include",
    "src/rp2_common/pico_runtime/include",
    "src/rp2_common/pico_runtime_init/include",
];

/// Build against the pinned pico-sdk without its runtime or CMake.
/// Reports a precise skip reason for a missing SDK or toolchain before returning
/// `None`; required firmware and build failures panic.
pub fn build_pico_sdk_freestanding(project: &PicoSdkProject<'_>) -> Option<Vec<u8>> {
    let sdk = require_pico_sdk(&pinned_pico_sdk_path())?;
    if !require_tools(&["arm-none-eabi-gcc"]) {
        return None;
    }
    assert!(
        !project.sources.is_empty(),
        "firmware project has no sources"
    );
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let shim = root.join("soc/rp-common/tests/firmware/pico-sdk-shim");
    let (cpu, platform_dir, defines, optimize) = match project.platform {
        PicoSdkPlatform::Rp2040 => (
            "-mcpu=cortex-m0plus",
            "rp2040",
            ["PICO_RP2040=1", "PICO_RP2350=0", "PICO_ARM=1"],
            "-Os",
        ),
        PicoSdkPlatform::Rp2350 => (
            "-mcpu=cortex-m33",
            "rp2350",
            ["PICO_RP2040=0", "PICO_RP2350=1", "PICO_ARM=1"],
            "-O2",
        ),
    };
    let out = build_scratch_dir();
    let mut objects = Vec::new();
    for (index, source) in project.sources.iter().enumerate() {
        let object = out.join(format!("source-{index}.o"));
        let mut cmd = Command::new("arm-none-eabi-gcc");
        cmd.args([
            cpu,
            "-mthumb",
            "-mfloat-abi=soft",
            optimize,
            "-nostdlib",
            "-ffreestanding",
            "-ffunction-sections",
            "-fdata-sections",
            "-c",
        ])
        .arg(repo_prefix_map())
        .arg("-I")
        .arg(&shim);
        for part in ["hardware_regs", "hardware_structs", "pico_platform"] {
            cmd.arg("-I")
                .arg(sdk.join(format!("src/{platform_dir}/{part}/include")));
        }
        for part in PICO_SDK_COMMON_INCLUDES {
            cmd.arg("-I").arg(sdk.join(part));
        }
        for define in defines
            .iter()
            .chain(["PICO_ON_DEVICE=1", "PICO_BUILD=1", "LIB_PICO_MULTICORE=1"].iter())
        {
            cmd.arg(format!("-D{define}"));
        }
        cmd.arg(source).arg("-o").arg(&object);
        run_step(&mut cmd);
        objects.push(object);
    }
    let elf = out.join("firmware.elf");
    let mut link = Command::new("arm-none-eabi-gcc");
    link.args([
        cpu,
        "-mthumb",
        "-mfloat-abi=soft",
        "-nostdlib",
        "-Wl,--gc-sections",
        "-T",
    ])
    .arg(project.linker_script)
    .arg(format!("-Wl,--undefined={}", project.root_symbol));
    for object in &objects {
        link.arg(object);
    }
    link.args(["-lgcc", "-o"]).arg(&elf);
    run_step(&mut link);
    Some(read_elf(&elf))
}

/// Use the pinned SDK source so fixture guards cannot drift with a global SDK.
/// Reports a precise skip reason before returning `None`.
pub fn pico_sdk_source(relative: &str) -> Option<PathBuf> {
    Some(require_pico_sdk(&pinned_pico_sdk_path())?.join(relative))
}

/// Keep RP2350 coprocessor fixtures tied to the pinned SDK headers.
/// Reports a precise skip reason before returning `None`.
pub fn build_pico_sdk_rp2350_firmware(manifest_dir: &str, name: &str) -> Option<Vec<u8>> {
    let dir = m33_firmware_dir(manifest_dir);
    let sources = match name {
        "rcp_ops" => vec![dir.join("rcp_ops.S")],
        "gpioc_ops" => vec![dir.join("gpioc_ops_startup.s"), dir.join("gpioc_ops.c")],
        _ => panic!("unknown SDK RP2350 firmware fixture: {name}"),
    };
    let root_symbol = match name {
        "rcp_ops" => "rcp_vectors",
        "gpioc_ops" => "gpioc_vectors",
        _ => unreachable!(),
    };
    build_pico_sdk_freestanding(&PicoSdkProject {
        platform: PicoSdkPlatform::Rp2350,
        sources: &sources.iter().map(PathBuf::as_path).collect::<Vec<_>>(),
        linker_script: &dir.join("minimal.ld"),
        root_symbol,
    })
}

/// Build the RP2350 DCP harness with the pinned SDK wrapper implementations.
/// The harness calls `__wrap_` names directly, matching WRAPPER_FUNC_NAME in
/// pico-sdk without requiring linker --wrap rules for every AEABI function.
/// Reports a precise skip reason before returning `None`.
pub fn build_pico_sdk_dcp(manifest_dir: &str, name: &str) -> Option<Vec<u8>> {
    assert!(matches!(name, "dcp_ops" | "dcp_ops_b"));
    let dir = m33_firmware_dir(manifest_dir);
    let sdk = require_pico_sdk(&pinned_pico_sdk_path())?;
    let sources = [
        dir.join(format!("{name}.S")),
        sdk.join("src/rp2_common/pico_double/double_aeabi_dcp.S"),
        sdk.join("src/rp2_common/pico_float/float_aeabi_dcp.S"),
    ];
    build_pico_sdk_freestanding(&PicoSdkProject {
        platform: PicoSdkPlatform::Rp2350,
        sources: &sources.iter().map(PathBuf::as_path).collect::<Vec<_>>(),
        linker_script: &dir.join("minimal.ld"),
        root_symbol: "dcp_vectors",
    })
}

/// Keep both RP multicore fixtures tied to the pinned SDK handshake.
/// Reports a precise skip reason before returning `None`.
pub fn build_pico_sdk_mc_launch(manifest_dir: &str, platform: PicoSdkPlatform) -> Option<Vec<u8>> {
    let dir = match platform {
        PicoSdkPlatform::Rp2040 => firmware_dir(manifest_dir),
        PicoSdkPlatform::Rp2350 => m33_firmware_dir(manifest_dir),
    };
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let sources = [
        dir.join("sdk_mc_launch_startup.s"),
        dir.join("sdk_mc_launch.c"),
        root.join("soc/rp-common/tests/firmware/sdk_mc_launch_environment.c"),
        require_pico_sdk(&pinned_pico_sdk_path())?
            .join("src/rp2_common/pico_multicore/multicore.c"),
    ];
    build_pico_sdk_freestanding(&PicoSdkProject {
        platform,
        sources: &sources.iter().map(PathBuf::as_path).collect::<Vec<_>>(),
        linker_script: &dir.join("minimal.ld"),
        root_symbol: "sdk_mc_vectors",
    })
}

/// Sources and options for a freestanding Cortex-M0+ firmware project.
pub struct M0Project<'a> {
    pub sources: &'a [&'a Path],
    pub includes: &'a [&'a Path],
    pub defines: &'a [&'a str],
    pub linker_script: &'a Path,
}

fn m0_compile_command(project: &M0Project<'_>, source: &Path, object: &Path) -> Command {
    let mut cmd = Command::new("arm-none-eabi-gcc");
    cmd.args([
        "-mcpu=cortex-m0plus",
        "-mthumb",
        "-Os",
        "-ffreestanding",
        "-nostdlib",
        "-c",
    ]);
    // __FILE__ strings (FreeRTOS configASSERT) land in .rodata, so an
    // absolute checkout path would move later sections and SRAM bank
    // placement, changing exact virtual-time results between checkouts.
    cmd.arg(repo_prefix_map());
    for include in project.includes {
        cmd.arg("-I").arg(include);
    }
    for define in project.defines {
        cmd.arg(format!("-D{define}"));
    }
    cmd.arg(canonical(source)).arg("-o").arg(object);
    cmd
}

/// Build independent C and assembly sources, then link with GCC's ARM helpers.
/// The firmware supplies any libc routines it needs (including memcpy/memset).
pub fn build_m0_project(project: &M0Project<'_>) -> Option<Vec<u8>> {
    if !require_tools(&["arm-none-eabi-gcc", "arm-none-eabi-as", "arm-none-eabi-ld"]) {
        return None;
    }
    assert!(
        !project.sources.is_empty(),
        "firmware project has no sources"
    );
    let out = build_scratch_dir();
    let mut objects = Vec::new();
    for (index, source) in project.sources.iter().enumerate() {
        let object = out.join(format!("source-{index}.o"));
        let mut cmd = m0_compile_command(project, source, &object);
        run_step(&mut cmd);
        objects.push(object);
    }
    let elf = out.join("firmware.elf");
    let mut link = Command::new("arm-none-eabi-gcc");
    link.args(["-mcpu=cortex-m0plus", "-mthumb", "-nostdlib", "-T"])
        .arg(project.linker_script);
    for object in &objects {
        link.arg(object);
    }
    link.args(["-lgcc", "-o"]).arg(&elf);
    run_step(&mut link);
    Some(read_elf(&elf))
}

/// Sources and options for a freestanding Cortex-M33 hard-float project.
/// This stays separate from `M0Project` until a shared ArmProject is introduced.
pub struct M33Project<'a> {
    pub sources: &'a [&'a Path],
    pub includes: &'a [&'a Path],
    pub defines: &'a [&'a str],
    pub linker_script: &'a Path,
}

/// Build independent C and assembly sources against the FPv5 hard-float multilib.
pub fn build_m33_project(project: &M33Project<'_>) -> Option<Vec<u8>> {
    if !require_tools(&["arm-none-eabi-gcc", "arm-none-eabi-as", "arm-none-eabi-ld"]) {
        return None;
    }
    if !has_hardfp_multilib() {
        require_toolchain_or_skip(
            "missing ARM hard-float multilib (arm-none-eabi-gcc v8-m.main+fp/hard)",
        );
        return None;
    }
    assert!(
        !project.sources.is_empty(),
        "firmware project has no sources"
    );
    let out = build_scratch_dir();
    let mut objects = Vec::new();
    for (index, source) in project.sources.iter().enumerate() {
        let object = out.join(format!("source-{index}.o"));
        let mut cmd = Command::new("arm-none-eabi-gcc");
        cmd.args(M33_HARDFP_FLAGS)
            .args(["-Os", "-ffreestanding", "-nostdlib", "-c"])
            .arg(repo_prefix_map());
        for include in project.includes {
            cmd.arg("-I").arg(include);
        }
        for define in project.defines {
            cmd.arg(format!("-D{define}"));
        }
        cmd.arg(canonical(source)).arg("-o").arg(&object);
        run_step(&mut cmd);
        objects.push(object);
    }
    let elf = out.join("firmware.elf");
    let mut link = Command::new("arm-none-eabi-gcc");
    link.args(M33_HARDFP_FLAGS)
        .args(["-nostdlib", "-T"])
        .arg(project.linker_script);
    for object in &objects {
        link.arg(object);
    }
    link.args(["-lgcc", "-o"]).arg(&elf);
    run_step(&mut link);
    Some(read_elf(&elf))
}

/// Maps the checkout's absolute path to `.` in `__FILE__` and debug info, so
/// firmware bytes (and the icount gate's firmware fingerprints) do not
/// depend on where the repository is checked out.
fn repo_prefix_map() -> String {
    let root = canonical(&Path::new(env!("CARGO_MANIFEST_DIR")).join(".."));
    format!("-ffile-prefix-map={}=.", root.display())
}

fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Build the Nucleo-F411RE Cortex-M4F FreeRTOS integration firmware.
pub fn build_f411_freertos(manifest_dir: &str) -> Option<Vec<u8>> {
    build_cm4f_freertos(manifest_dir, "nucleo-f411re")
}

/// Build the Nucleo-F446RE Cortex-M4F FreeRTOS integration firmware.
pub fn build_f446_freertos(manifest_dir: &str) -> Option<Vec<u8>> {
    build_cm4f_freertos(manifest_dir, "nucleo-f446re")
}

/// Build the Nucleo-L476RG Cortex-M4F FreeRTOS integration firmware.
pub fn build_l476_freertos(manifest_dir: &str) -> Option<Vec<u8>> {
    build_cm4f_freertos(manifest_dir, "nucleo-l476rg")
}

fn build_cm4f_freertos(manifest_dir: &str, board: &str) -> Option<Vec<u8>> {
    build_stm32_freertos(
        manifest_dir,
        board,
        "ARM_CM4F",
        "v7e-m+fp/hard",
        &[
            "-mcpu=cortex-m4",
            "-mthumb",
            "-mfpu=fpv4-sp-d16",
            "-mfloat-abi=hard",
        ],
    )
}

/// Build the Blue Pill Cortex-M3 FreeRTOS integration firmware.
pub fn build_f103_freertos(manifest_dir: &str) -> Option<Vec<u8>> {
    build_stm32_freertos(
        manifest_dir,
        "blue-pill",
        "ARM_CM3",
        "v7-m/nofp",
        &["-mcpu=cortex-m3", "-mthumb", "-mfloat-abi=soft"],
    )
}

/// ST's GCC reset vector and SystemInit with the Cortex-M7 hard-float newlib.
pub fn build_h743_cmsis(manifest_dir: &str) -> Option<Vec<u8>> {
    h743_cmsis(manifest_dir, None)
}

pub fn build_h743_cube_adc(manifest_dir: &str) -> Option<Vec<u8>> {
    let suffixes = ["", "_adc", "_adc_ex", "_dma", "_dma_ex", "_rcc", "_rcc_ex"];
    h743_cmsis(manifest_dir, Some(("adc.c", &suffixes)))
}

pub fn build_h743_cube_uart(manifest_dir: &str) -> Option<Vec<u8>> {
    h743_cmsis(manifest_dir, Some(("uart.c", &[])))
}

pub fn build_h743_cube_rtc(manifest_dir: &str) -> Option<Vec<u8>> {
    h743_cmsis(manifest_dir, Some(("rtc.c", &["_rtc", "_rtc_ex"])))
}

/// `cube` names the application and the STM32CubeH7 driver files it needs.
fn h743_cmsis(manifest_dir: &str, cube: Option<(&str, &[&str])>) -> Option<Vec<u8>> {
    let gcc = "arm-none-eabi-gcc";
    if !require_tools(&[gcc]) {
        return None;
    }
    let flags = [
        "-mcpu=cortex-m7",
        "-mthumb",
        "-mfpu=fpv5-d16",
        "-mfloat-abi=hard",
    ];
    let fixture = Path::new(manifest_dir).join("tests/firmware-cmsis");
    let vendor = Path::new(manifest_dir).join("../../third_party");
    let core = vendor.join("cmsis-6/CMSIS/Core/Include");
    let device = vendor.join("cmsis-device-h7");
    let templates = device.join("Source/Templates");
    if !core.join("core_cm7.h").exists() || !templates.join("system_stm32h7xx.c").exists() {
        require_toolchain_or_skip("missing CMSIS 6 or cmsis-device-h7 submodule");
        return None;
    }
    for name in ["nano.specs", "libm.a", "libc_nano.a"] {
        let Ok(query) = Command::new(gcc)
            .args(flags)
            .arg(format!("-print-file-name={name}"))
            .output()
        else {
            require_toolchain_or_skip("cannot query ARM newlib");
            return None;
        };
        if !query.status.success()
            || !Path::new(String::from_utf8_lossy(&query.stdout).trim()).is_file()
        {
            require_toolchain_or_skip(&format!("missing Cortex-M7 newlib {name}"));
            return None;
        }
    }
    let out = build_scratch_dir();
    let elf = out.join("cmsis.elf");
    let mut cmd = Command::new(gcc);
    if let Some((_, suffixes)) = cube {
        let drivers = vendor.join("zephyr-modules/hal_stm32/stm32cube/stm32h7xx/drivers");
        if !drivers.join("src/stm32h7xx_hal_adc.c").exists() {
            require_toolchain_or_skip("missing STM32CubeH7 drivers in hal_stm32");
            return None;
        }
        cmd.arg("-I").arg(drivers.join("include"));
        for suffix in suffixes {
            cmd.arg(drivers.join(format!("src/stm32h7xx_hal{suffix}.c")));
        }
    }
    run_step(
        cmd.args(flags)
            .args([
                "-O2",
                "-fno-math-errno",
                "-DSTM32H743xx",
                "--specs=nano.specs",
                "-nostartfiles",
                "-ffunction-sections",
                "-fdata-sections",
                "-Wl,--gc-sections",
            ])
            .arg(repo_prefix_map())
            .arg("-I")
            .arg(core)
            .arg("-I")
            .arg(device.join("Include"))
            .arg("-T")
            .arg(fixture.join("h743.ld"))
            .arg(templates.join("gcc/startup_stm32h743xx.s"))
            .arg(templates.join("system_stm32h7xx.c"))
            .arg(fixture.join(cube.map_or("main.c", |(app, _)| app)))
            .arg("-lm")
            .arg("-o")
            .arg(&elf),
    );
    Some(read_elf(&elf))
}

/// ARM_CM7/r0p1 includes the r0p0/r0p1 erratum 837070 workaround.
/// It runs unchanged on r1p1, where ST normally uses ARM_CM4F.
pub fn build_h743_freertos(manifest_dir: &str) -> Option<Vec<u8>> {
    build_stm32_freertos(
        manifest_dir,
        "nucleo-h743zi2",
        "ARM_CM7/r0p1",
        "v7e-m+dp/hard",
        &[
            "-mcpu=cortex-m7",
            "-mthumb",
            "-mfpu=fpv5-d16",
            "-mfloat-abi=hard",
        ],
    )
}

fn build_stm32_freertos(
    manifest_dir: &str,
    board: &str,
    port: &str,
    multidir: &str,
    flags: &[&str],
) -> Option<Vec<u8>> {
    if !require_tools(&["arm-none-eabi-gcc", "arm-none-eabi-as", "arm-none-eabi-ld"]) {
        return None;
    }
    let Ok(multilib) = Command::new("arm-none-eabi-gcc")
        .args(flags)
        .arg("-print-multi-directory")
        .output()
    else {
        require_toolchain_or_skip("cannot query ARM multilib");
        return None;
    };
    if !multilib.status.success()
        || !String::from_utf8_lossy(&multilib.stdout)
            .trim()
            .ends_with(multidir)
    {
        require_toolchain_or_skip(&format!("missing ARM {multidir} multilib"));
        return None;
    }
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let kernel = workspace.join("third_party/freertos-kernel");
    if !kernel.join("tasks.c").exists() {
        require_toolchain_or_skip("FreeRTOS-Kernel submodule not initialised");
        return None;
    }
    let manifest = Path::new(manifest_dir);
    let candidates = [
        manifest.to_path_buf(),
        manifest.join("../../board").join(board),
        manifest.join("../board").join(board),
    ];
    let (fixture_file, startup) = if port == "ARM_CM4F" {
        ("spare_irq.h", "startup.S")
    } else {
        ("minimal.ld", "startup.s")
    };
    let fixture = candidates
        .into_iter()
        .filter(|p| p.ends_with(board))
        .map(|p| p.join("tests/firmware-freertos"))
        .find(|p| p.join(fixture_file).exists())
        .expect("missing STM32 FreeRTOS fixture");
    let dir = if port == "ARM_CM4F" {
        workspace.join("board/nucleo-f411re/tests/firmware-freertos")
    } else {
        fixture.clone()
    };
    let hardware = if board == "nucleo-l476rg" {
        &fixture
    } else {
        &dir
    };
    let port = kernel.join("portable/GCC").join(port);
    let sources = [
        dir.join(startup),
        dir.join("main.c"),
        hardware.join("board.c"),
        dir.join("libc_min.c"),
        kernel.join("tasks.c"),
        kernel.join("list.c"),
        kernel.join("queue.c"),
        kernel.join("timers.c"),
        port.join("port.c"),
        kernel.join("portable/MemMang/heap_4.c"),
    ];
    let out = build_scratch_dir();
    let mut objects = Vec::new();
    for (index, source) in sources.iter().enumerate() {
        let object = out.join(format!("source-{index}.o"));
        let mut cmd = Command::new("arm-none-eabi-gcc");
        cmd.args(flags)
            .args(["-Os", "-ffreestanding", "-nostdlib", "-c"])
            .arg(repo_prefix_map())
            .arg("-I")
            .arg(&fixture)
            .arg("-I")
            .arg(&dir)
            .arg("-I")
            .arg(kernel.join("include"))
            .arg("-I")
            .arg(&port)
            .arg(canonical(source))
            .arg("-o")
            .arg(&object);
        run_step(&mut cmd);
        objects.push(object);
    }
    let elf = out.join("firmware.elf");
    let mut link = Command::new("arm-none-eabi-gcc");
    link.args(flags)
        .args(["-nostdlib", "-T"])
        .arg(hardware.join("minimal.ld"));
    for object in &objects {
        link.arg(object);
    }
    link.args(["-lgcc", "-o"]).arg(&elf);
    run_step(&mut link);
    Some(read_elf(&elf))
}

/// Build the Cortex-M0+ FreeRTOS ARM_CM0 port with the G071 board fixture.
pub fn build_g071_freertos(manifest_dir: &str) -> Option<Vec<u8>> {
    if !require_tools(&["arm-none-eabi-gcc", "arm-none-eabi-as", "arm-none-eabi-ld"]) {
        return None;
    }
    let Ok(multilib) = Command::new("arm-none-eabi-gcc")
        .args(["-mcpu=cortex-m0plus", "-mthumb", "-print-multi-directory"])
        .output()
    else {
        return None;
    };
    if !multilib.status.success()
        || !String::from_utf8_lossy(&multilib.stdout)
            .trim()
            .ends_with("v6-m/nofp")
    {
        require_toolchain_or_skip("missing ARM v6-m no-FP multilib");
        return None;
    }
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let kernel = workspace.join("third_party/freertos-kernel");
    if !kernel.join("tasks.c").exists() {
        require_toolchain_or_skip("FreeRTOS-Kernel submodule not initialised");
        return None;
    }
    let manifest = Path::new(manifest_dir);
    let candidates = [
        manifest.join("tests/firmware-freertos"),
        manifest.join("../../board/nucleo-g071rb/tests/firmware-freertos"),
        manifest.join("../board/nucleo-g071rb/tests/firmware-freertos"),
    ];
    let dir = candidates
        .iter()
        .find(|p| p.join("minimal.ld").exists())
        .unwrap_or(&candidates[0]);
    let port = kernel.join("portable/GCC/ARM_CM0");
    let sources = [
        dir.join("startup.s"),
        dir.join("main.c"),
        dir.join("board.c"),
        dir.join("libc_min.c"),
        kernel.join("tasks.c"),
        kernel.join("list.c"),
        kernel.join("queue.c"),
        kernel.join("timers.c"),
        port.join("port.c"),
        port.join("portasm.c"),
        kernel.join("portable/MemMang/heap_4.c"),
    ];
    let out = build_scratch_dir();
    let mut objects = Vec::new();
    for (index, source) in sources.iter().enumerate() {
        let object = out.join(format!("source-{index}.o"));
        run_step(
            Command::new("arm-none-eabi-gcc")
                .args([
                    "-mcpu=cortex-m0plus",
                    "-mthumb",
                    "-Os",
                    "-ffreestanding",
                    "-nostdlib",
                    "-c",
                ])
                .arg(repo_prefix_map())
                .arg("-I")
                .arg(dir)
                .arg("-I")
                .arg(kernel.join("include"))
                .arg("-I")
                .arg(&port)
                .arg(canonical(source))
                .arg("-o")
                .arg(&object),
        );
        objects.push(object);
    }
    let elf = out.join("firmware.elf");
    let mut link = Command::new("arm-none-eabi-gcc");
    link.args(["-mcpu=cortex-m0plus", "-mthumb", "-nostdlib", "-T"])
        .arg(dir.join("minimal.ld"));
    for object in &objects {
        link.arg(object);
    }
    link.args(["-lgcc", "-o"]).arg(&elf);
    run_step(&mut link);
    Some(read_elf(&elf))
}

/// Build the RP2350 FreeRTOS integration firmware for tests and perf workloads.
pub fn build_rp2350_freertos(manifest_dir: &str) -> Option<Vec<u8>> {
    rp2350_freertos(manifest_dir, None)
}

/// Build FreeRTOS tasks that keep the RP2350 busy for a fixed share of the time.
pub fn build_rp2350_freertos_load(manifest_dir: &str) -> Option<Vec<u8>> {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let main = workspace.join("perf/firmware/freertos-load/main.c");
    rp2350_freertos(manifest_dir, Some(main))
}

fn rp2350_freertos(manifest_dir: &str, main: Option<PathBuf>) -> Option<Vec<u8>> {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let kernel = workspace.join("third_party/freertos-kernel");
    if !kernel.join("tasks.c").exists() {
        require_toolchain_or_skip(
            "FreeRTOS-Kernel submodule not initialised; run \
             `git submodule update --init third_party/freertos-kernel`",
        );
        return None;
    }
    let manifest = Path::new(manifest_dir);
    let candidates = [
        manifest.join("tests/firmware-freertos"),
        manifest.join("../../soc/rp2350/tests/firmware-freertos"),
        manifest.join("../soc/rp2350/tests/firmware-freertos"),
    ];
    let dir = candidates
        .iter()
        .find(|path| path.join("minimal.ld").exists())
        .unwrap_or(&candidates[0]);
    let port = kernel.join("portable/GCC/ARM_CM33_NTZ/non_secure");
    let sources = [
        dir.join("startup.s"),
        main.unwrap_or_else(|| dir.join("main.c")),
        dir.join("board.c"),
        dir.join("libc_min.c"),
        kernel.join("tasks.c"),
        kernel.join("list.c"),
        kernel.join("queue.c"),
        kernel.join("timers.c"),
        port.join("port.c"),
        port.join("portasm.c"),
        kernel.join("portable/MemMang/heap_4.c"),
    ];
    let refs: Vec<&Path> = sources.iter().map(PathBuf::as_path).collect();
    build_m33_project(&M33Project {
        sources: &refs,
        includes: &[dir, &kernel.join("include"), &port],
        defines: &["INCLUDE_xTaskDelayUntil=1"],
        linker_script: &dir.join("minimal.ld"),
    })
}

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
    build_avr_asm_with(manifest_dir, name, &[])
}

/// [`build_avr_asm`] with macros such as `WORKAROUND=1`.
pub fn build_avr_asm_with(manifest_dir: &str, name: &str, macros: &[&str]) -> Option<Vec<u8>> {
    let dir = avr_firmware_dir(manifest_dir);
    let out = build_scratch_dir();
    let src = dir.join(format!("{name}.S"));
    let elf = out.join(format!("{name}.elf"));

    if !require_tools(&["clang", "avr-ld"]) {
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
        require_toolchain_or_skip("clang lacks --target=avr support");
        return None;
    }

    // clang can assemble + link AVR in one step
    let output = Command::new("clang")
        .args([
            "--target=avr",
            "-mmcu=atmega328p",
            "-nostdlib",
            "-Wl,-e,__start",
        ])
        .args(macros.iter().map(|m| format!("-D{m}")))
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
/// Returns `None` if `uv` is not available; a failed build panics.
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
        panic!("PlatformIO project missing: {}", dir.display());
    }

    if !has_tool("uv") {
        require_toolchain_or_skip("missing uv for PlatformIO firmware");
        return None;
    }

    // Concurrent `pio run`s race: on a fresh $HOME both try to create
    // ~/.platformio (FileExistsError), and builds of the same env share
    // `.pio/build/<env>`. Test threads and separate test processes (nextest,
    // two cargo invocations) both build here, so hold an exclusive file lock
    // over the build and the read of its output.
    let pio_dir = dir.join(".pio");
    std::fs::create_dir_all(&pio_dir)
        .unwrap_or_else(|e| panic!("cannot create {}: {e}", pio_dir.display()));
    let lock_path = pio_dir.join("mimop-build.lock");
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&lock_path)
        .unwrap_or_else(|e| panic!("cannot open {}: {e}", lock_path.display()));
    lock.lock()
        .unwrap_or_else(|e| panic!("cannot lock {}: {e}", lock_path.display()));
    run_step(
        Command::new("uv")
            .args(["run", "pio", "run", "-e", env_name])
            .current_dir(&dir),
    );

    let hex_path = dir.join(format!(".pio/build/{env_name}/firmware.hex"));
    Some(std::fs::read(&hex_path).expect("failed to read PlatformIO firmware.hex"))
}

/// ELFs built from the standalone RP2040 Embassy workspace.
pub struct EmbassyElfs {
    pub gpio_async: Vec<u8>,
    pub usb_serial: Vec<u8>,
    pub hello: Vec<u8>,
    pub uart_irq: Vec<u8>,
}

/// Whether the thumbv6m-none-eabi rust-std is installed. `rustc --print
/// target-libdir` prints a path even when it is absent, so look for libcore.
pub fn thumbv6m_rust_std_installed() -> bool {
    rust_std_installed("thumbv6m-none-eabi")
}

/// Whether the Cortex-M4F target has its prebuilt core library.
pub fn thumbv7em_rust_std_installed() -> bool {
    rust_std_installed("thumbv7em-none-eabihf")
}

fn rust_std_installed(target: &str) -> bool {
    let libdir = Command::new("rustc")
        .args(["--print", "target-libdir", "--target", target])
        .output()
        .expect("failed to query rustc target libdir");
    assert!(
        libdir.status.success(),
        "rustc target query failed: {libdir:?}"
    );
    let path = PathBuf::from(
        String::from_utf8(libdir.stdout)
            .expect("non-UTF-8 libdir")
            .trim(),
    );
    path.read_dir()
        .ok()
        .map(|entries| {
            entries.filter_map(Result::ok).any(|entry| {
                entry.file_name().to_string_lossy().starts_with("libcore-")
                    && entry.path().extension().is_some_and(|ext| ext == "rlib")
            })
        })
        .unwrap_or(false)
}

/// The M33 target can be installed on a different toolchain from the host.
pub fn build_rp2350_embassy_usb(manifest_dir: &str) -> Option<Vec<u8>> {
    build_rp2350_embassy_bin(manifest_dir, "usb_serial")
}

pub fn build_rp2350_embassy_gpio(manifest_dir: &str) -> Option<Vec<u8>> {
    build_rp2350_embassy_bin(manifest_dir, "gpio_async")
}

fn build_rp2350_embassy_bin(manifest_dir: &str, bin: &str) -> Option<Vec<u8>> {
    let target = "thumbv8m.main-none-eabihf";
    let mut cargo = Command::new("cargo");
    if !rust_std_installed(target) {
        let list = Command::new("rustup")
            .args(["toolchain", "list"])
            .output()
            .ok()?;
        let names = String::from_utf8(list.stdout).ok()?;
        let name = names
            .lines()
            .filter_map(|l| l.split_whitespace().next())
            .find(|name| {
                Command::new("rustup")
                    .args(["target", "list", "--installed", "--toolchain", name])
                    .output()
                    .is_ok_and(|o| {
                        String::from_utf8_lossy(&o.stdout)
                            .lines()
                            .any(|t| t == target)
                    })
            })?;
        cargo.env("RUSTUP_TOOLCHAIN", name);
    }
    let dir = Path::new(manifest_dir).join("../rp2040/tests/firmware-embassy");
    let metadata = Command::new("cargo")
        .args([
            "metadata",
            "--locked",
            "--format-version",
            "1",
            "--filter-platform",
            target,
            "--no-default-features",
            "--features",
            "rp235xa",
        ])
        .current_dir(&dir)
        .output()
        .expect("query cached Embassy crates");
    if !metadata.status.success() {
        let error = String::from_utf8_lossy(&metadata.stderr);
        if error.contains("--offline") || error.contains("offline mode") {
            require_toolchain_or_skip(&format!("Embassy dependencies missing from cache: {error}"));
            return None;
        }
        panic!("Embassy metadata: {error}");
    }
    let out = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| dir.join("target"))
        .join("embassy2350");
    run_step(
        cargo
            .args([
                "build",
                "--release",
                "--locked",
                "--bin",
                bin,
                "--target",
                target,
                "--no-default-features",
                "--features",
                "rp235xa",
                "--target-dir",
            ])
            .arg(&out)
            .env("RUSTFLAGS", "-C link-arg=--nmagic -C link-arg=-Tlink.x")
            .current_dir(dir),
    );
    Some(read_elf(&out.join(target).join("release").join(bin)))
}

/// Build the pinned Embassy firmware, skipping only when thumbv6m rust-std is absent.
pub fn build_embassy(manifest_dir: &str) -> Option<EmbassyElfs> {
    if !thumbv6m_rust_std_installed() {
        require_toolchain_or_skip("missing thumbv6m-none-eabi rust-std for Embassy firmware");
        return None;
    }
    let manifest = Path::new(manifest_dir);
    let candidates = [
        manifest.join("tests/firmware-embassy"),
        manifest.join("../../soc/rp2040/tests/firmware-embassy"),
        manifest.join("../soc/rp2040/tests/firmware-embassy"),
    ];
    let dir = candidates
        .iter()
        .find(|path| path.join("Cargo.toml").exists())
        .unwrap_or(&candidates[0]);
    run_step(
        Command::new("cargo")
            .args(["build", "--release", "--bins", "--locked", "--target-dir"])
            .arg(dir.join("target"))
            .current_dir(dir)
            .env_remove("CARGO_TARGET_DIR"),
    );
    let elf_dir = dir.join("target/thumbv6m-none-eabi/release");
    Some(EmbassyElfs {
        gpio_async: read_elf(&elf_dir.join("gpio_async")),
        usb_serial: read_elf(&elf_dir.join("usb_serial")),
        hello: read_elf(&elf_dir.join("embassy_hello")),
        uart_irq: read_elf(&elf_dir.join("embassy_uart_irq")),
    })
}

fn build_f103_bins(manifest_dir: &str, fixture: &str) -> Option<PathBuf> {
    if !rust_std_installed("thumbv7m-none-eabi") {
        require_toolchain_or_skip("missing thumbv7m-none-eabi rust-std for Blue Pill firmware");
        return None;
    }
    let dir = Path::new(manifest_dir).join("tests").join(fixture);
    if fixture == "firmware-hal"
        && !dir
            .join("../../../../third_party/stm32f1xx-hal/examples/blinky.rs")
            .exists()
    {
        require_toolchain_or_skip("missing third_party/stm32f1xx-hal submodule");
        return None;
    }
    run_step(
        Command::new("cargo")
            .args([
                "build",
                "--release",
                "--bins",
                "--locked",
                "-j",
                "4",
                "--target-dir",
            ])
            .arg(dir.join("target"))
            .current_dir(&dir),
    );
    Some(dir.join("target/thumbv7m-none-eabi/release"))
}

/// Blue Pill HAL examples for Cortex-M3.
pub struct F103HalElfs {
    pub can_echo: Vec<u8>,
    pub i2c_ten: Vec<u8>,
    pub spi_slave: Vec<u8>,
    pub i2c_scanner: Vec<u8>,
    pub spi_dma: Vec<u8>,
    pub spi: Vec<u8>,
    pub blinky: Vec<u8>,
    pub blinky_timer_irq: Vec<u8>,
    pub pwm: Vec<u8>,
    pub serial: Vec<u8>,
    pub serial_dma_tx: Vec<u8>,
    pub adc_dma_circ: Vec<u8>,
    pub exti: Vec<u8>,
}

/// Build the standalone HAL workspace under the Blue Pill board manifest.
pub fn build_f103_hal(manifest_dir: &str) -> Option<F103HalElfs> {
    let dir = build_f103_bins(manifest_dir, "firmware-hal")?;
    Some(F103HalElfs {
        can_echo: read_elf(&dir.join("can-echo")),
        i2c_ten: read_elf(&dir.join("i2c_ten")),
        spi_slave: read_elf(&dir.join("spi_slave")),
        i2c_scanner: read_elf(&dir.join("i2c_scanner")),
        spi_dma: read_elf(&dir.join("spi-dma")),
        spi: read_elf(&dir.join("spi")),
        blinky: read_elf(&dir.join("blinky")),
        blinky_timer_irq: read_elf(&dir.join("blinky_timer_irq")),
        pwm: read_elf(&dir.join("pwm")),
        serial: read_elf(&dir.join("serial")),
        serial_dma_tx: read_elf(&dir.join("serial-dma-tx")),
        adc_dma_circ: read_elf(&dir.join("adc-dma-circ")),
        exti: read_elf(&dir.join("exti")),
    })
}

/// Blue Pill Embassy examples for Cortex-M3.
pub struct F103EmbassyElfs {
    pub blinky: Vec<u8>,
    pub hello: Vec<u8>,
    pub adc: Vec<u8>,
    pub input_capture: Vec<u8>,
    pub pwm_input: Vec<u8>,
}

/// Build the standalone Embassy workspace under the Blue Pill board manifest.
pub fn build_f103_embassy(manifest_dir: &str) -> Option<F103EmbassyElfs> {
    let dir = build_f103_bins(manifest_dir, "firmware-embassy")?;
    Some(F103EmbassyElfs {
        blinky: read_elf(&dir.join("blinky")),
        hello: read_elf(&dir.join("hello")),
        adc: read_elf(&dir.join("adc")),
        input_capture: read_elf(&dir.join("input_capture")),
        pwm_input: read_elf(&dir.join("pwm_input")),
    })
}

fn cm4f_firmware_dir(manifest_dir: &str, board: &str, fixture: &str) -> PathBuf {
    let manifest = Path::new(manifest_dir);
    let candidates = [
        manifest.to_path_buf(),
        manifest.join("../../board").join(board),
        manifest.join("../board").join(board),
    ];
    candidates
        .into_iter()
        .filter(|p| p.ends_with(board))
        .map(|p| p.join("tests").join(fixture))
        .find(|p| p.join("Cargo.toml").exists())
        .expect("missing Cortex-M4F firmware workspace")
}

fn build_l476_bins(manifest_dir: &str, fixture: &str, pll: bool) -> Option<PathBuf> {
    if !thumbv7em_rust_std_installed() {
        require_toolchain_or_skip("missing thumbv7em-none-eabihf rust-std for STM32L476 firmware");
        return None;
    }
    let dir = cm4f_firmware_dir(manifest_dir, "nucleo-l476rg", fixture);
    if fixture.starts_with("firmware-hal")
        && !dir
            .join("../../../../third_party/stm32l4xx-hal/examples/serial.rs")
            .exists()
    {
        require_toolchain_or_skip("missing third_party/stm32l4xx-hal submodule");
        return None;
    }
    let mut cmd = Command::new("cargo");
    cmd.current_dir(&dir)
        .args(["build", "--locked", "-j", "4", "--target-dir"])
        .arg(dir.join("target"));
    let profile = if pll {
        cmd.args([
            "--profile",
            "pll80",
            "--features",
            "pll80",
            "--bin",
            "blinky",
        ]);
        "pll80"
    } else {
        cmd.args(["--release", "--bins"]);
        "release"
    };
    run_step(&mut cmd);
    Some(dir.join("target/thumbv7em-none-eabihf").join(profile))
}

/// ELF images for the Nucleo-L476RG stm32l4xx-hal examples.
pub struct L476HalElfs {
    pub can: Vec<u8>,
    pub uart4: Vec<u8>,
    pub spi_slave: Vec<u8>,
    pub spi_dma_rxtx: Vec<u8>,
    pub spi_write: Vec<u8>,
    pub adc: Vec<u8>,
    /// External interrupt on the user button.
    pub irq_button: Vec<u8>,
    /// Serial loopback.
    pub serial: Vec<u8>,
    /// USART2 transfers using DMA.
    pub serial_dma_us2: Vec<u8>,
    /// PLL configuration with serial output.
    pub pll_config: Vec<u8>,
    /// Timer PWM output.
    pub pwm: Vec<u8>,
}

/// Build the Nucleo-L476RG stm32l4xx-hal examples.
pub fn build_l476_hal(manifest_dir: &str) -> Option<L476HalElfs> {
    let dir = build_l476_bins(manifest_dir, "firmware-hal", false)?;
    // A separate crate keeps the bus examples' dependencies from changing the
    // other HAL ELFs, whose bytes the icount baseline fingerprints.
    let bus = build_l476_bins(manifest_dir, "firmware-hal-bus", false)?;
    Some(L476HalElfs {
        can: read_elf(&dir.join("can")),
        uart4: read_elf(&dir.join("uart4")),
        spi_slave: read_elf(&bus.join("spi_slave")),
        spi_dma_rxtx: read_elf(&bus.join("spi_dma_rxtx")),
        spi_write: read_elf(&bus.join("spi_write")),
        adc: read_elf(&dir.join("adc")),
        irq_button: read_elf(&dir.join("irq_button")),
        serial: read_elf(&dir.join("serial")),
        serial_dma_us2: read_elf(&dir.join("serial_dma_us2")),
        pll_config: read_elf(&dir.join("pll_config")),
        pwm: read_elf(&dir.join("pwm")),
    })
}

pub struct L476EmbassyElfs {
    pub adc: Vec<u8>,
    pub adc_dma: Vec<u8>,
    pub blinky: Vec<u8>,
    pub blinky_pll: Vec<u8>,
    pub button_exti: Vec<u8>,
    pub usart: Vec<u8>,
    pub usart_dma: Vec<u8>,
}

pub fn build_l476_embassy(manifest_dir: &str) -> Option<L476EmbassyElfs> {
    let dir = build_l476_bins(manifest_dir, "firmware-embassy", false)?;
    let pll = build_l476_bins(manifest_dir, "firmware-embassy", true)?;
    Some(L476EmbassyElfs {
        adc: read_elf(&dir.join("adc")),
        adc_dma: read_elf(&dir.join("adc_dma")),
        blinky: read_elf(&dir.join("blinky")),
        blinky_pll: read_elf(&pll.join("blinky")),
        button_exti: read_elf(&dir.join("button_exti")),
        usart: read_elf(&dir.join("usart")),
        usart_dma: read_elf(&dir.join("usart_dma")),
    })
}

fn build_f4_bins(manifest_dir: &str, board: &str, fixture: &str) -> Option<PathBuf> {
    if !thumbv7em_rust_std_installed() {
        require_toolchain_or_skip("missing thumbv7em-none-eabihf rust-std for STM32F4 firmware");
        return None;
    }
    let dir = cm4f_firmware_dir(manifest_dir, board, fixture);
    if fixture.starts_with("firmware-hal")
        && !dir
            .join("../../../../third_party/stm32f4xx-hal/examples/blinky-timer-irq.rs")
            .exists()
    {
        require_toolchain_or_skip(
            "missing third_party/stm32f4xx-hal submodule: run `git submodule update --init third_party/stm32f4xx-hal`",
        );
        return None;
    }
    run_step(
        Command::new("cargo")
            .args(["build", "--release", "--bins", "--locked", "--target-dir"])
            .arg(dir.join("target"))
            .current_dir(&dir)
            .env_remove("CARGO_TARGET_DIR")
            // The standalone workspaces have their own Cargo.lock and must fetch
            // crates the main workspace does not vendor.
            .env_remove("CARGO_NET_OFFLINE"),
    );
    Some(dir.join("target/thumbv7em-none-eabihf/release"))
}

/// Nucleo-F446RE HAL firmware images.
pub struct F446Elfs {
    pub dac: Vec<u8>,
    pub can: Vec<u8>,
    pub usart3: Vec<u8>,
    pub delay_syst_blinky: Vec<u8>,
    pub blinky_timer_irq: Vec<u8>,
    pub pwm: Vec<u8>,
    pub blinky: Vec<u8>,
    pub serial: Vec<u8>,
}

/// Build the Nucleo-F446RE HAL examples when the toolchain is available.
pub fn build_f446_hal(manifest_dir: &str) -> Option<F446Elfs> {
    let dir = build_f4_bins(manifest_dir, "nucleo-f446re", "firmware-hal")?;
    Some(F446Elfs {
        dac: read_elf(&dir.join("dac")),
        can: read_elf(&dir.join("can")),
        usart3: read_elf(&dir.join("usart3")),
        delay_syst_blinky: read_elf(&dir.join("delay-syst-blinky")),
        blinky_timer_irq: read_elf(&dir.join("blinky-timer-irq")),
        pwm: read_elf(&dir.join("pwm")),
        blinky: read_elf(&dir.join("blinky")),
        serial: read_elf(&dir.join("serial")),
    })
}

/// Nucleo-F446RE Embassy firmware images.
pub struct F446EmbassyElfs {
    pub spi_slave: Vec<u8>,
    pub blinky: Vec<u8>,
    pub serial: Vec<u8>,
}

/// Build the Nucleo-F446RE Embassy examples when the toolchain is available.
pub fn build_f446_embassy(manifest_dir: &str) -> Option<F446EmbassyElfs> {
    let dir = build_f4_bins(manifest_dir, "nucleo-f446re", "firmware-embassy")?;
    Some(F446EmbassyElfs {
        spi_slave: read_elf(&dir.join("spi_slave")),
        blinky: read_elf(&dir.join("blinky")),
        serial: read_elf(&dir.join("usart")),
    })
}

/// ELFs built from stm32f4xx-hal 0.23.0 examples for Nucleo-F411RE.
pub struct F411HalElfs {
    pub i2c_ten: Vec<u8>,
    pub spi_slave: Vec<u8>,
    pub i2c_scanner: Vec<u8>,
    pub spi_dma: Vec<u8>,
    pub blinky: Vec<u8>,
    pub delay_syst_blinky: Vec<u8>,
    pub delay_timer_blinky: Vec<u8>,
    pub blinky_timer_irq: Vec<u8>,
    pub serial: Vec<u8>,
    pub pwm: Vec<u8>,
}

/// Build the standalone HAL workspace. Only an absent target may skip locally.
pub fn build_f411_hal(manifest_dir: &str) -> Option<F411HalElfs> {
    let elf_dir = build_f4_bins(manifest_dir, "nucleo-f411re", "firmware-hal")?;
    // A separate crate keeps the bus examples' dependencies from changing the
    // other HAL ELFs, whose bytes the icount baseline fingerprints.
    let bus = build_f4_bins(manifest_dir, "nucleo-f411re", "firmware-hal-bus")?;
    Some(F411HalElfs {
        i2c_ten: read_elf(&bus.join("i2c_ten")),
        spi_slave: read_elf(&bus.join("spi_slave")),
        i2c_scanner: read_elf(&bus.join("i2c_scanner")),
        spi_dma: read_elf(&bus.join("spi-dma")),
        blinky: read_elf(&elf_dir.join("blinky")),
        delay_syst_blinky: read_elf(&elf_dir.join("delay-syst-blinky")),
        delay_timer_blinky: read_elf(&elf_dir.join("delay-timer-blinky")),
        blinky_timer_irq: read_elf(&elf_dir.join("blinky-timer-irq")),
        serial: read_elf(&elf_dir.join("serial")),
        pwm: read_elf(&elf_dir.join("pwm")),
    })
}

/// Unmodified upstream RTIC 2 timer capture example.
pub fn build_f411_hal_rtic2(manifest_dir: &str) -> Option<Vec<u8>> {
    build_f411_rtic(
        manifest_dir,
        "firmware-hal-rtic2",
        "rtic2-timer-input-capture",
        true,
    )
}

/// Nucleo clock port of the upstream RTIC 1 ADC DMA example.
pub fn build_f411_hal_rtic1(manifest_dir: &str) -> Option<Vec<u8>> {
    build_f411_rtic(manifest_dir, "firmware-hal-rtic1", "rtic-adc-dma", false)
}

fn build_f411_rtic(
    manifest_dir: &str,
    crate_name: &str,
    bin: &str,
    upstream: bool,
) -> Option<Vec<u8>> {
    if !thumbv7em_rust_std_installed() {
        require_toolchain_or_skip("missing thumbv7em-none-eabihf rust-std for RTIC firmware");
        return None;
    }
    let manifest = Path::new(manifest_dir);
    let candidates = [
        manifest.join("tests").join(crate_name),
        manifest
            .join("../../board/nucleo-f411re/tests")
            .join(crate_name),
        manifest
            .join("../board/nucleo-f411re/tests")
            .join(crate_name),
    ];
    let dir = candidates
        .iter()
        .find(|p| p.join("Cargo.toml").exists())
        .unwrap_or(&candidates[0]);
    let upstream_file = if upstream {
        "rtic2-timer-input-capture.rs"
    } else {
        "rtic-adc-dma.rs"
    };
    if !dir
        .join("../../../../third_party/stm32f4xx-hal/examples")
        .join(upstream_file)
        .exists()
    {
        require_toolchain_or_skip("missing third_party/stm32f4xx-hal submodule");
        return None;
    }
    run_step(
        Command::new("cargo")
            .args([
                "build",
                "--release",
                "--locked",
                "--bin",
                bin,
                "--target-dir",
            ])
            .arg(dir.join("target"))
            .current_dir(dir)
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("CARGO_NET_OFFLINE"),
    );
    Some(read_elf(
        &dir.join("target/thumbv7em-none-eabihf/release").join(bin),
    ))
}

/// ELFs ported from embassy-stm32 v0.6.0 examples/stm32f4.
pub struct F411EmbassyElfs {
    pub blinky: Vec<u8>,
    pub button_exti: Vec<u8>,
    pub usart: Vec<u8>,
    pub usart_buffered: Vec<u8>,
    pub usart_dma: Vec<u8>,
    pub pwm: Vec<u8>,
    pub ws2812_pwm: Vec<u8>,
    pub adc: Vec<u8>,
    pub input_capture: Vec<u8>,
}

/// Build the standalone F411 Embassy workspace (DEFMT_LOG comes from its .cargo/config.toml).
pub fn build_f411_embassy(manifest_dir: &str) -> Option<F411EmbassyElfs> {
    let elves = build_f4_bins(manifest_dir, "nucleo-f411re", "firmware-embassy")?;
    Some(F411EmbassyElfs {
        blinky: read_elf(&elves.join("blinky")),
        button_exti: read_elf(&elves.join("button_exti")),
        usart: read_elf(&elves.join("usart")),
        usart_buffered: read_elf(&elves.join("usart_buffered")),
        usart_dma: read_elf(&elves.join("usart_dma")),
        pwm: read_elf(&elves.join("pwm")),
        ws2812_pwm: read_elf(&elves.join("ws2812_pwm")),
        adc: read_elf(&elves.join("adc")),
        input_capture: read_elf(&elves.join("input_capture")),
    })
}

/// Upstream stm32h7xx-hal 0.16.0 examples for Nucleo-H743ZI2.
pub struct H743HalElfs {
    pub temperature: Vec<u8>,
    pub adc12_parallel: Vec<u8>,
    pub adc12: Vec<u8>,
    pub adc_dma: Vec<u8>,
    pub adc: Vec<u8>,
    pub flash: Vec<u8>,
    pub i2c4_bdma: Vec<u8>,
    pub i2c: Vec<u8>,
    pub i2s: Vec<u8>,
    pub spi_send_frames: Vec<u8>,
    pub spi_hardware_cs: Vec<u8>,
    pub spi_dma: Vec<u8>,
    pub spi: Vec<u8>,
    pub cache480: Vec<u8>,
    pub dma: Vec<u8>,
    pub mdma: Vec<u8>,
    pub mdma_bursts: Vec<u8>,
    pub fractional_pll: Vec<u8>,
    pub fractional_p: Vec<u8>,
    pub tick_timer: Vec<u8>,
    pub exti_interrupt: Vec<u8>,
    pub blinky_timer: Vec<u8>,
    pub vos0: Vec<u8>,
    pub blinky: Vec<u8>,
    pub dma_pipeline: Vec<u8>,
    pub half_duplex: Vec<u8>,
    pub serial: Vec<u8>,
    pub gpio_with_input: Vec<u8>,
    pub rcc: Vec<u8>,
    pub reset_reason: Vec<u8>,
}

fn build_h743_bins(manifest_dir: &str, fixture: &str) -> Option<PathBuf> {
    if !thumbv7em_rust_std_installed() {
        require_toolchain_or_skip("missing thumbv7em-none-eabihf rust-std for H743 firmware");
        return None;
    }
    let manifest = Path::new(manifest_dir);
    let board = if fixture == "firmware-embassy-crypto" {
        "board/nucleo-h753zi"
    } else {
        "board/nucleo-h743zi2"
    };
    let dir = [
        manifest.to_path_buf(),
        manifest.join("../..").join(board),
        manifest.join("..").join(board),
    ]
    .into_iter()
    .filter(|p| p.ends_with(board))
    .map(|p| p.join("tests").join(fixture))
    .find(|p| p.join("Cargo.toml").exists())
    .expect("missing H743 fixture");
    let hal = fixture.starts_with("firmware-hal");
    if hal
        && !dir
            .join("../../../../third_party/stm32h7xx-hal/examples/blinky.rs")
            .exists()
    {
        require_toolchain_or_skip("missing third_party/stm32h7xx-hal submodule");
        return None;
    }
    let mut cmd = Command::new("cargo");
    cmd.args(["build", "-j", "3", "--release", "--bins", "--locked"]);
    if hal {
        // Upstream dma.rs denies warnings and takes references to static mut.
        cmd.args([
            "--config",
            r#"target.thumbv7em-none-eabihf.rustflags=["-Astatic_mut_refs"]"#,
        ]);
    }
    run_step(
        cmd.arg("--target-dir")
            .arg(dir.join("target"))
            .current_dir(&dir),
    );
    Some(dir.join("target/thumbv7em-none-eabihf/release"))
}

pub fn build_h743_hal_eth(manifest_dir: &str) -> Option<Vec<u8>> {
    Some(read_elf(
        &build_h743_bins(manifest_dir, "firmware-hal-eth")?.join("ethernet"),
    ))
}
pub fn build_h753_embassy_crypto(manifest_dir: &str) -> Option<Vec<u8>> {
    Some(read_elf(
        &build_h743_bins(manifest_dir, "firmware-embassy-crypto")?
            .join("mimop-test-fw-h753-embassy-crypto"),
    ))
}

pub fn build_h743_embassy_eth(manifest_dir: &str) -> Option<Vec<u8>> {
    Some(read_elf(
        &build_h743_bins(manifest_dir, "firmware-embassy-eth")?.join("udp_echo"),
    ))
}

pub struct H743EmbassyElfs {
    pub can_fd: Vec<u8>,
    pub spi_slave: Vec<u8>,
    pub adc: Vec<u8>,
    pub blinky: Vec<u8>,
    pub blinky480: Vec<u8>,
    pub button_exti: Vec<u8>,
    pub half_duplex: Vec<u8>,
    pub usart: Vec<u8>,
    pub usart_dma: Vec<u8>,
}

pub fn build_h743_embassy(manifest_dir: &str) -> Option<H743EmbassyElfs> {
    let bin = build_h743_bins(manifest_dir, "firmware-embassy")?;
    Some(H743EmbassyElfs {
        can_fd: read_elf(&bin.join("can_fd")),
        spi_slave: read_elf(&bin.join("spi_slave")),
        adc: read_elf(&bin.join("adc")),
        blinky: read_elf(&bin.join("blinky")),
        blinky480: read_elf(&bin.join("blinky480")),
        button_exti: read_elf(&bin.join("button_exti")),
        half_duplex: read_elf(&bin.join("half_duplex")),
        usart: read_elf(&bin.join("usart")),
        usart_dma: read_elf(&bin.join("usart_dma")),
    })
}

pub fn build_h743_hal(manifest_dir: &str) -> Option<H743HalElfs> {
    let bin = build_h743_bins(manifest_dir, "firmware-hal")?;
    Some(H743HalElfs {
        temperature: read_elf(&bin.join("temperature")),
        adc12_parallel: read_elf(&bin.join("adc12_parallel")),
        adc12: read_elf(&bin.join("adc12")),
        adc_dma: read_elf(&bin.join("adc_dma")),
        adc: read_elf(&bin.join("adc")),
        flash: read_elf(&bin.join("flash")),
        i2c4_bdma: read_elf(&bin.join("i2c4_bdma")),
        i2c: read_elf(&bin.join("i2c")),
        i2s: read_elf(&bin.join("i2s")),
        spi_send_frames: read_elf(&bin.join("spi_send_frames")),
        spi_hardware_cs: read_elf(&bin.join("spi_hardware_cs")),
        spi_dma: read_elf(&bin.join("spi-dma")),
        spi: read_elf(&bin.join("spi")),
        cache480: read_elf(&bin.join("cache480")),
        dma: read_elf(&bin.join("dma")),
        mdma: read_elf(&bin.join("mdma")),
        mdma_bursts: read_elf(&bin.join("mdma_bursts")),
        fractional_pll: read_elf(&bin.join("fractional-pll")),
        fractional_p: read_elf(&bin.join("fractional-p")),
        tick_timer: read_elf(&bin.join("tick_timer")),
        exti_interrupt: read_elf(&bin.join("exti_interrupt")),
        blinky_timer: read_elf(&bin.join("blinky_timer")),
        vos0: read_elf(&bin.join("vos0")),
        blinky: read_elf(&bin.join("blinky")),
        dma_pipeline: read_elf(&bin.join("dma_pipeline")),
        half_duplex: read_elf(&bin.join("half_duplex")),
        serial: read_elf(&bin.join("serial")),
        gpio_with_input: read_elf(&bin.join("gpio_with_input")),
        rcc: read_elf(&bin.join("rcc")),
        reset_reason: read_elf(&bin.join("reset_reason")),
    })
}

/// ELFs built from stm32g0xx-hal 0.2.0 examples for Nucleo-G071RB.
pub struct G071HalElfs {
    pub i2c_slave: Vec<u8>,
    pub i2c: Vec<u8>,
    pub blinky: Vec<u8>,
    pub blinky_timer: Vec<u8>,
    pub button: Vec<u8>,
    pub uart: Vec<u8>,
    pub pwm: Vec<u8>,
}

/// Build the standalone G071 HAL workspace with its own target directory.
pub fn build_g071_hal(manifest_dir: &str) -> Option<G071HalElfs> {
    let dir = g071_firmware_dir(manifest_dir, "firmware-hal");
    if !thumbv6m_rust_std_installed() {
        require_toolchain_or_skip("missing thumbv6m-none-eabi rust-std for G071 HAL firmware");
        return None;
    }
    if !dir
        .join("../../../../third_party/stm32g0xx-hal/examples/blinky.rs")
        .exists()
    {
        require_toolchain_or_skip("missing third_party/stm32g0xx-hal submodule");
        return None;
    }
    build_g071_rust(&dir);
    let elves = dir.join("target/thumbv6m-none-eabi/release");
    Some(G071HalElfs {
        i2c_slave: read_elf(&elves.join("i2c_slave")),
        i2c: read_elf(&elves.join("i2c")),
        blinky: read_elf(&elves.join("blinky")),
        blinky_timer: read_elf(&elves.join("blinky_timer")),
        button: read_elf(&elves.join("button")),
        uart: read_elf(&elves.join("uart")),
        pwm: read_elf(&elves.join("pwm")),
    })
}

/// ELFs ported from Embassy's stm32g0 examples at the pinned upstream commit.
pub struct G071EmbassyElfs {
    pub i2c_slave: Vec<u8>,
    pub spi_slave: Vec<u8>,
    pub blinky: Vec<u8>,
    pub button_exti: Vec<u8>,
    pub usart: Vec<u8>,
    pub usart_dma: Vec<u8>,
    pub usart_buffered: Vec<u8>,
    pub adc: Vec<u8>,
    pub input_capture: Vec<u8>,
    pub pwm_input: Vec<u8>,
}

pub fn build_g071_embassy(manifest_dir: &str) -> Option<G071EmbassyElfs> {
    let dir = g071_firmware_dir(manifest_dir, "firmware-embassy");
    if !thumbv6m_rust_std_installed() {
        require_toolchain_or_skip("missing thumbv6m-none-eabi rust-std for G071 Embassy firmware");
        return None;
    }
    build_g071_rust(&dir);
    let elves = dir.join("target/thumbv6m-none-eabi/release");
    Some(G071EmbassyElfs {
        i2c_slave: read_elf(&elves.join("i2c_slave")),
        spi_slave: read_elf(&elves.join("spi_slave")),
        blinky: read_elf(&elves.join("blinky")),
        button_exti: read_elf(&elves.join("button_exti")),
        usart: read_elf(&elves.join("usart")),
        usart_dma: read_elf(&elves.join("usart_dma")),
        usart_buffered: read_elf(&elves.join("usart_buffered")),
        adc: read_elf(&elves.join("adc")),
        input_capture: read_elf(&elves.join("input_capture")),
        pwm_input: read_elf(&elves.join("pwm_input")),
    })
}

fn g071_firmware_dir(manifest_dir: &str, crate_name: &str) -> PathBuf {
    let manifest = Path::new(manifest_dir);
    let candidates = [
        manifest.join("tests").join(crate_name),
        manifest
            .join("../../board/nucleo-g071rb/tests")
            .join(crate_name),
        manifest
            .join("../board/nucleo-g071rb/tests")
            .join(crate_name),
    ];
    candidates
        .iter()
        .find(|path| path.join("Cargo.toml").exists())
        .unwrap_or(&candidates[0])
        .to_path_buf()
}

fn build_g071_rust(dir: &Path) {
    run_step(
        Command::new("cargo")
            .args(["build", "--release", "--bins", "--locked", "--target-dir"])
            .arg(dir.join("target"))
            .current_dir(dir)
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("CARGO_NET_OFFLINE"),
    );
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

/// Build one binary in a standalone thumbv6m firmware workspace.
/// A missing target skips locally; a failed build or missing ELF panics.
pub fn build_thumbv6m_firmware(fw_dir: &Path, bin_name: &str) -> Option<PathBuf> {
    if !thumbv6m_rust_std_installed() {
        require_toolchain_or_skip("missing thumbv6m-none-eabi rust-std");
        return None;
    }
    run_step(
        Command::new("cargo")
            .args(["build", "--release", "--locked", "--bin", bin_name])
            .env_remove("CARGO_TARGET_DIR")
            .current_dir(fw_dir),
    );
    let elf = fw_dir
        .join("target/thumbv6m-none-eabi/release")
        .join(bin_name);
    assert!(
        elf.exists(),
        "firmware build succeeded but ELF is missing: {}",
        elf.display()
    );
    Some(elf)
}

/// Build an embedded Rust firmware ELF from the firmware-rs project.
pub fn build_rs(manifest_dir: &str, bin_name: &str) -> Option<Vec<u8>> {
    let dir = firmware_rs_dir(manifest_dir);
    let elf = build_thumbv6m_firmware(&dir, bin_name)?;
    Some(read_elf(&elf))
}

pub fn assert_i2c_scan(text: &str, addresses: &[u8]) {
    use std::fmt::Write;
    let mut expected = String::from("Start i2c scanning...\n\n");
    for addr in 0..128 {
        if addresses.contains(&addr) {
            write!(expected, "{addr:02x}").unwrap();
        } else {
            expected.push_str("..");
        }
        expected.push(if addr % 16 == 15 { '\n' } else { ' ' });
    }
    expected.push_str("\nDone!\n");
    assert_eq!(text, expected);
}

pub fn replay_rtt_text<B: mimop::board::Board + mimop::state::SaveState>(
    board: &mut B,
    end: u64,
) -> String {
    let saved = board.save_state().unwrap();
    let reference = run_rtt_text(board, end, true);
    board.restore_state(&saved).unwrap();
    let batched = run_rtt_text(board, end, false);
    assert_eq!(reference, batched);
    batched
}

fn run_rtt_text(board: &mut impl mimop::board::Board, end: u64, step: bool) -> String {
    use mimop::{
        rtt_poller::{RttPoller, RttPollerConfig},
        time::Tick,
    };
    let range = board.rtt_capability().unwrap().scan_range;
    let mut poller = RttPoller::with_config(RttPollerConfig {
        symbol_addr: None,
        sram_base: range.sram_base,
        sram_size: range.sram_size,
    });
    let mut output = Vec::new();
    while board.current_tick().0 < end {
        let limit = Tick((board.current_tick().0 + 10_000).min(end));
        if step {
            while board.current_tick() < limit {
                assert!(board.step_one(), "{:?}", board.halt_reason());
            }
        } else {
            board.run_until(limit);
        }
        assert!(!board.is_halted(), "{:?}", board.halt_reason());
        if let Some((bytes, defmt)) = poller.poll(board.rtt_capability().unwrap().memory) {
            assert!(!defmt);
            output.extend(bytes);
        }
    }
    String::from_utf8(output).unwrap()
}

#[cfg(test)]
mod tests {
    //! Contract of the ARM build helpers: a missing toolchain is a skip
    //! (`None`), but a toolchain that is present and rejects the sources
    //! must fail loudly (panic carrying the tool's stderr) so a broken
    //! firmware source can never pass as "toolchain unavailable".

    use super::*;
    use std::panic::{AssertUnwindSafe, catch_unwind};

    const ARM_ASM: [&str; 2] = ["arm-none-eabi-as", "arm-none-eabi-ld"];
    const ARM_C: [&str; 3] = ["arm-none-eabi-gcc", "arm-none-eabi-as", "arm-none-eabi-ld"];

    /// A throwaway "crate" whose `tests/firmware/` holds the given files
    /// plus the real RP2350 and F411 linker scripts.
    fn fake_manifest(files: &[(&str, &str)]) -> (crate::scratch::ScratchDir, String) {
        let scratch = build_scratch_dir();
        let root = scratch.join("manifest");
        let fw = root.join("tests/firmware");
        std::fs::create_dir_all(&fw).unwrap();
        let ld = m33_firmware_dir(env!("CARGO_MANIFEST_DIR")).join("minimal.ld");
        std::fs::copy(ld, fw.join("minimal.ld")).unwrap();
        let f411 = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../board/nucleo-f411re/tests/firmware/f411.ld");
        std::fs::copy(f411, fw.join("f411.ld")).unwrap();
        for (name, body) in files {
            std::fs::write(fw.join(name), body).unwrap();
        }
        (scratch, root.to_str().unwrap().to_string())
    }

    /// Run `build`, expecting a panic whose message contains `needle`.
    #[track_caller]
    fn expect_build_panic(what: &str, needle: &str, build: impl FnOnce() -> Option<Vec<u8>>) {
        let err = catch_unwind(AssertUnwindSafe(build))
            .expect_err(&format!("{what}: a failing build must panic, not skip"));
        let msg = err
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| err.downcast_ref::<&str>().map(|s| s.to_string()))
            .unwrap_or_default();
        assert!(
            msg.contains(needle),
            "{what}: panic message lacks the tool output ({needle:?}):\n{msg}"
        );
    }

    const BAD_ASM: &str = ".syntax unified\n.thumb\n    this_is_not_an_insn r0\n";
    const BAD_C: &str = "int main(void) { return this_is_not_declared; }\n";
    const GOOD_C: &str = "int main(void) { return 0; }\n";
    const GOOD_ASM: &str = ".syntax unified\n.thumb\n.global _start\n_start:\n    b .\n";
    /// Assembles fine, fails at link time (undefined symbol).
    const LINK_FAIL_ASM: &str =
        ".syntax unified\n.thumb\n.global _start\n_start:\n    bl no_such_symbol\n";

    #[test]
    fn m0_project_command_keeps_sources_includes_and_defines() {
        let project = M0Project {
            sources: &[],
            includes: &[Path::new("inc one"), Path::new("inc-two")],
            defines: &["FEATURE=1", "OTHER"],
            linker_script: Path::new("link.ld"),
        };
        let command = m0_compile_command(&project, Path::new("task.c"), Path::new("task.o"));
        let args: Vec<_> = command
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(args.windows(2).any(|w| w == ["-I", "inc one"]));
        assert!(args.windows(2).any(|w| w == ["-I", "inc-two"]));
        assert!(args.contains(&"-DFEATURE=1".to_owned()));
        assert!(args.contains(&"-DOTHER".to_owned()));
        assert!(args.ends_with(&["task.c".to_owned(), "-o".to_owned(), "task.o".to_owned()]));
    }

    #[test]
    fn asm_assemble_failure_panics_with_stderr() {
        let (_scratch, m) = fake_manifest(&[("bad.s", BAD_ASM)]);
        if !has_tools(&ARM_ASM) {
            assert!(!has_tools(&ARM_ASM));
            return;
        }
        expect_build_panic("build_m33_asm", "this_is_not_an_insn", || {
            build_m33_asm(&m, "bad")
        });
        expect_build_panic("build_asm", "this_is_not_an_insn", || build_asm(&m, "bad"));
        if has_tools(&ARM_C) {
            expect_build_panic("build_m4_asm", "this_is_not_an_insn", || {
                build_m4_asm(&m, "bad")
            });
        }
    }

    #[test]
    fn asm_link_failure_panics_with_stderr() {
        if !has_tools(&ARM_ASM) {
            return;
        }
        let (_scratch, m) = fake_manifest(&[("linkfail.s", LINK_FAIL_ASM)]);
        expect_build_panic("build_m33_asm", "no_such_symbol", || {
            build_m33_asm(&m, "linkfail")
        });
        expect_build_panic("build_asm", "no_such_symbol", || build_asm(&m, "linkfail"));
        if has_tools(&ARM_C) {
            expect_build_panic("build_m4_asm", "no_such_symbol", || {
                build_m4_asm(&m, "linkfail")
            });
        }
    }

    #[test]
    fn c_compile_failure_panics_with_stderr() {
        let (_scratch, m) = fake_manifest(&[("bad.c", BAD_C), ("bad_startup.s", GOOD_ASM)]);
        if has_tools(&ARM_C) {
            expect_build_panic("build_m33_c", "this_is_not_declared", || {
                build_m33_c(&m, "bad")
            });
            expect_build_panic("build_c", "this_is_not_declared", || build_c(&m, "bad"));
        } else {
            assert!(!has_tools(&ARM_C));
        }
        if has_hardfp_multilib() {
            expect_build_panic("build_m33_c_hardfp", "this_is_not_declared", || {
                build_m33_c_hardfp(&m, "bad")
            });
        } else {
            assert!(!has_hardfp_multilib());
        }
    }

    #[test]
    fn c_startup_failure_panics_with_stderr() {
        let (_scratch, m) = fake_manifest(&[("ok.c", GOOD_C), ("ok_startup.s", BAD_ASM)]);
        if has_tools(&ARM_C) {
            expect_build_panic("build_m33_c", "this_is_not_an_insn", || {
                build_m33_c(&m, "ok")
            });
            expect_build_panic("build_c", "this_is_not_an_insn", || build_c(&m, "ok"));
        }
        if has_hardfp_multilib() {
            expect_build_panic("build_m33_c_hardfp", "this_is_not_an_insn", || {
                build_m33_c_hardfp(&m, "ok")
            });
        }
    }

    #[test]
    fn good_sources_still_build() {
        let (_scratch, m) = fake_manifest(&[
            ("good.s", GOOD_ASM),
            ("good.c", GOOD_C),
            ("good_startup.s", GOOD_ASM),
        ]);
        if has_tools(&ARM_C) {
            for elf in [
                build_m33_asm(&m, "good"),
                build_m4_asm(&m, "good"),
                build_asm(&m, "good"),
                build_m33_c(&m, "good"),
                build_c(&m, "good"),
            ] {
                assert_eq!(&elf.expect("builds")[..4], b"\x7fELF");
            }
        }
        if has_hardfp_multilib() {
            let elf = build_m33_c_hardfp(&m, "good").expect("builds");
            assert_eq!(&elf[..4], b"\x7fELF");
        }
    }
}

/// Build the standalone nRF fixtures in the caller's target directory.
pub fn build_nrf(manifest_dir: &str, fixture: &str, bin: &str) -> Option<Vec<u8>> {
    if !thumbv7em_rust_std_installed() {
        require_toolchain_or_skip("missing thumbv7em-none-eabihf for nRF52840 firmware");
        return None;
    }
    let dir = cm4f_firmware_dir(manifest_dir, "nrf52840-dk", fixture);
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| dir.join("target"));
    run_step(
        Command::new("cargo")
            .args(["build", "--locked", "-j4", "--bin", bin, "--target-dir"])
            .arg(&target)
            .current_dir(&dir),
    );
    Some(read_elf(
        &target.join("thumbv7em-none-eabihf/debug").join(bin),
    ))
}
