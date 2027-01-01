#[test]
fn tiny_native_runs() {
    let ids = mimop_icount::workloads::ids();
    for id in [
        "ch32x035/busy_loop/run_until",
        "ch32x035/polling/run_until",
        "nrf52840/busy_loop/run_until",
        "nrf52840/uarte_dma/run_until",
        "nrf52840/radio/run_until",
        "rp2040/pwm_fade/run_until",
        "rp2350/pwm_fade/run_until",
        "rp2350/block_thrash/run_until",
        "rp2350/call_thrash/run_until",
        "rp2350/dualcore_block_thrash/run_until",
    ] {
        assert!(ids.iter().any(|candidate| candidate == id), "{id}");
    }
    let out = mimop_testkit::scratch::ScratchDir::new("icount-test");
    if let Err(e) = mimop_icount::workloads::build_all(out.path()) {
        if e.contains("missing toolchain")
            || e.contains("missing FreeRTOS-Kernel submodule")
            || e.contains("missing third_party/stm32f4xx-hal submodule")
            || e.contains("missing third_party/stm32g0xx-hal submodule")
            || e.contains("missing third_party/stm32l4xx-hal submodule")
            || e.contains("missing third_party/stm32h7xx-hal submodule")
        {
            mimop_testkit::toolchain::require_toolchain_or_skip(&e);
            return;
        }
        panic!("{e}");
    }
    for id in ids {
        let amount = if id == "stm32l476/stop2_wake/run_until" {
            80_000
        } else if id.contains("millis_compute") {
            64_000
        } else {
            2_000
        };
        let warmup = if matches!(
            id.as_str(),
            "rp2350/dualcore_compute/run_until"
                | "rp2350/dualcore_pio/run_until"
                | "rp2350/freertos/run_until"
                | "stm32f103/blink_systick/run_until"
                | "stm32f103/clock72_irq/run_until"
                | "stm32f103/freertos/run_until"
                | "stm32f103/tim_pwm/run_until"
                | "stm32f411/freertos/run_until"
                | "stm32f446/freertos/run_until"
                | "stm32f411/hal_tim_delay/run_until"
                | "stm32f411/embassy_blinky/run_until"
                | "stm32f446/embassy_blinky/run_until"
                | "stm32l476/freertos/run_until"
                | "stm32l476/embassy_blinky/run_until"
                | "stm32l476/hal_serial/run_until"
                | "stm32l476/hello_sleep/run_until"
                | "stm32l476/stop2_wake/run_until"
                | "stm32h743/clock400_systick/run_until"
                | "stm32h743/freertos/run_until"
                | "stm32h743/hal_blinky/run_until"
                | "stm32g071/hello_sleep/run_until"
                | "stm32g071/freertos/run_until"
                | "stm32g071/hal_blinky_timer/run_until"
                | "stm32g071/embassy_blinky/run_until"
                | "rp2040/dma_uart_tx_loop/run_until"
                | "rp2040/dma_blocks2/run_until"
                | "rp2040/dma_blocks4/run_until"
                | "rp2040/dma_scatter/run_until"
                | "rp2040/dma_psm_held/run_until"
                | "rp2350/dma_uart_tx_loop/run_until"
                | "rp2350/dma_memcpy_loop/run_until"
        ) {
            mimop_icount::workloads::WARMUP
        } else {
            1000
        };
        let result = mimop_icount::workloads::run(&id, out.path(), amount, warmup).unwrap();
        if id.contains("dma_uart_tx_loop")
            || id == "rp2350/dma_memcpy_loop/run_until"
            || matches!(
                id.as_str(),
                "rp2040/pio_uart_tx/run_until" | "rp2040/pio_ws2812/run_until"
            )
        {
            eprintln!(
                "{id}: {:.2}% {}",
                result.path.ratio_pct(),
                result.path.counter
            );
        }
        assert!(result.ticks > 0, "{id}");
        assert!(result.path.violation().is_none(), "{id}: {:?}", result.path);
    }
}

#[test]
fn stm32_workload_contract() {
    let ids = mimop_icount::workloads::ids();
    for id in [
        "stm32f103/busy_loop/run_until",
        "stm32f103/busy_loop/step_one",
        "stm32f103/blink_systick/run_until",
        "stm32f103/clock72_irq/run_until",
        "stm32f103/freertos/run_until",
        "stm32f103/tim_pwm/run_until",
        "stm32f411/busy_loop/run_until",
        "stm32f411/busy_loop/step_one",
        "stm32f411/mpu_loop/run_until",
        "stm32f411/mpu_loop/step_one",
        "stm32f411/tim_dma_pwm/run_until",
        "stm32f411/adc_scan_trgo/run_until",
        "stm32f446/busy_loop/run_until",
        "stm32f446/busy_loop/step_one",
        "stm32f446/mpu_loop/run_until",
        "stm32f446/mpu_loop/step_one",
        "stm32l476/mpu_loop/run_until",
        "stm32l476/mpu_loop/step_one",
        "stm32f411/freertos/run_until",
        "stm32f446/freertos/run_until",
        "stm32f411/hal_tim_delay/run_until",
        "stm32f411/hal_syst_delay/run_until",
        "stm32f411/embassy_blinky/run_until",
        "stm32f446/embassy_blinky/run_until",
        "stm32h743/busy_loop/run_until",
        "stm32h743/busy_loop/step_one",
        "stm32h743/mem_loop/run_until",
        "stm32h743/mem_loop/step_one",
        "stm32h743/mpu_loop/run_until",
        "stm32h743/mpu_loop/step_one",
        "stm32h743/mdma_loop/run_until",
        "stm32h743/clock400_systick/run_until",
        "stm32h743/freertos/run_until",
        "stm32h743/hal_blinky/run_until",
        "stm32h743/stop_wake/run_until",
    ] {
        assert!(ids.iter().any(|candidate| candidate == id), "{id}");
    }
    let out = mimop_testkit::scratch::ScratchDir::new("icount-stm32-test");
    if let Err(e) = mimop_icount::workloads::build_all(out.path()) {
        if e.contains("missing toolchain")
            || e.contains("missing FreeRTOS-Kernel submodule")
            || e.contains("missing third_party/stm32f4xx-hal submodule")
            || e.contains("missing third_party/stm32g0xx-hal submodule")
            || e.contains("missing third_party/stm32l4xx-hal submodule")
            || e.contains("missing third_party/stm32h7xx-hal submodule")
        {
            mimop_testkit::toolchain::require_toolchain_or_skip(&e);
            return;
        }
        panic!("{e}");
    }
    for (id, expected_counter, min_pct) in [
        ("stm32f103/busy_loop/run_until", "batched_ticks/ticks", 90.0),
        ("stm32f103/busy_loop/step_one", "batched_ticks/ticks", 0.0),
        (
            "stm32f103/blink_systick/run_until",
            "poll_ff_ticks/ticks",
            90.0,
        ),
        (
            "stm32f103/clock72_irq/run_until",
            "sleep_ff_ticks/ticks",
            95.0,
        ),
        ("stm32f103/freertos/run_until", "sleep_ff_ticks/ticks", 80.0),
        ("stm32f103/tim_pwm/run_until", "sleep_ff_ticks/ticks", 75.0),
        ("stm32f411/busy_loop/run_until", "batched_ticks/ticks", 90.0),
        ("stm32f411/busy_loop/step_one", "batched_ticks/ticks", 0.0),
        (
            "stm32f411/tim_dma_pwm/run_until",
            "batched_ticks/ticks",
            70.0,
        ),
        (
            "stm32f411/adc_scan_trgo/run_until",
            "batched_ticks/ticks",
            60.0,
        ),
        ("stm32f446/busy_loop/run_until", "batched_ticks/ticks", 90.0),
        ("stm32f446/busy_loop/step_one", "batched_ticks/ticks", 0.0),
        ("stm32f411/freertos/run_until", "sleep_ff_ticks/ticks", 80.0),
        ("stm32f446/freertos/run_until", "sleep_ff_ticks/ticks", 80.0),
        (
            "stm32f411/hal_tim_delay/run_until",
            "poll_ff_ticks/ticks",
            90.0,
        ),
        (
            "stm32f411/hal_syst_delay/run_until",
            "poll_ff_ticks/ticks",
            90.0,
        ),
        (
            "stm32f411/embassy_blinky/run_until",
            "sleep_ff_ticks/ticks",
            95.0,
        ),
        (
            "stm32f446/embassy_blinky/run_until",
            "sleep_ff_ticks/ticks",
            95.0,
        ),
        ("stm32h743/busy_loop/run_until", "batched_ticks/ticks", 90.0),
        ("stm32h743/busy_loop/step_one", "batched_ticks/ticks", 0.0),
        (
            "stm32h743/clock400_systick/run_until",
            "sleep_ff_ticks/ticks",
            95.0,
        ),
        ("stm32h743/freertos/run_until", "sleep_ff_ticks/ticks", 80.0),
        (
            "stm32h743/hal_blinky/run_until",
            "poll_ff_ticks/ticks",
            90.0,
        ),
        (
            "stm32h743/stop_wake/run_until",
            "sleep_ff_ticks/ticks",
            60.0,
        ),
    ] {
        let result = mimop_icount::workloads::run(id, out.path(), 2_000, 200_000).unwrap();
        if id.contains("tim_dma_pwm") || id.contains("adc_scan_trgo") || id.contains("stop_wake") {
            eprintln!(
                "{id}: {:.2}% {} {}",
                result.path.ratio_pct(),
                result.path.counter,
                result.path.count
            );
        }
        assert_eq!(result.path.counter, expected_counter, "{id}");
        assert!(
            result.path.ratio_pct() >= min_pct,
            "{id}: {:?}",
            result.path
        );
        assert!(result.path.violation().is_none(), "{id}: {:?}", result.path);
    }
}

#[test]
fn g071_workload_contract() {
    let ids = mimop_icount::workloads::ids();
    for id in [
        "stm32g071/busy_loop/run_until",
        "stm32g071/busy_loop/step_one",
        "stm32g071/call_loop/run_until",
        "stm32g071/hello_sleep/run_until",
        "stm32g071/freertos/run_until",
        "stm32g071/hal_blinky_timer/run_until",
        "stm32g071/embassy_blinky/run_until",
    ] {
        assert!(ids.iter().any(|candidate| candidate == id), "{id}");
    }
}

#[test]
fn l476_workload_contract() {
    use mimop_icount::workloads::{WARMUP, run};
    let out = mimop_testkit::scratch::ScratchDir::new("icount-l476");
    let dir = out.path().join("stm32l476");
    std::fs::create_dir_all(&dir).unwrap();
    for (name, source, driver) in [
        ("busy_loop", "busy_loop", "run_until"),
        ("busy_loop", "busy_loop", "step_one"),
        ("mpu_loop", "mpu_loop", "run_until"),
        ("mpu_loop", "mpu_loop", "step_one"),
        ("call_loop", "call_loop", "run_until"),
        ("hello_sleep", "hello", "run_until"),
        ("stop2_wake", "stop2", "run_until"),
        ("freertos", "freertos", "run_until"),
        ("embassy_blinky", "blinky", "run_until"),
        ("hal_serial", "serial", "run_until"),
    ] {
        use mimop_testkit::firmware;
        let manifest = env!("CARGO_MANIFEST_DIR");
        let elf = match source {
            "freertos" => firmware::build_l476_freertos(manifest),
            "blinky" => firmware::build_l476_embassy(manifest).map(|f| f.blinky),
            "serial" => firmware::build_l476_hal(manifest).map(|f| f.serial),
            _ => firmware::build_l476_asm(manifest, source),
        };
        let Some(elf) = elf else {
            return;
        };
        std::fs::write(dir.join(format!("{name}.elf")), elf).unwrap();
        let id = format!("stm32l476/{name}/{driver}");
        let result = run(&id, out.path(), 80_000, WARMUP).unwrap();
        assert_eq!(result.ticks, 80_000);
        assert!(result.path.violation().is_none(), "{id}: {:?}", result.path);
        if matches!(name, "stop2_wake" | "hello_sleep") {
            assert_eq!(result.path.counter, "sleep_ff_ticks/ticks");
            // Sleeping through every scheduled wake would also satisfy a lower bound.
            assert!(result.path.count < result.ticks);
        }
    }
}

// Keep the MPU and DMA path guards runnable with just the ARM toolchain.
#[test]
fn loop_paths() {
    use mimop_icount::workloads::{Path, run};
    use mimop_testkit::firmware::*;
    let out = mimop_testkit::scratch::ScratchDir::new("icount-loops");
    let manifest = env!("CARGO_MANIFEST_DIR");
    type Builder = fn(&str, &str) -> Option<Vec<u8>>;
    for (soc, name, build) in [
        ("rp2040", "mpu_loop", build_asm as Builder),
        ("stm32f411", "mpu_loop", build_m4_asm),
        ("stm32f446", "mpu_loop", build_f446_asm),
        ("stm32l476", "mpu_loop", build_l476_asm),
        ("stm32g071", "mpu_loop", build_m0plus_asm),
        ("stm32h743", "busy_loop", build_h743_asm),
        ("stm32h743", "mem_loop", build_h743_asm),
        ("stm32h743", "mpu_loop", build_h743_asm),
        ("stm32h743", "mdma_loop", build_h743_asm),
    ] {
        let dir = out.path().join(soc);
        std::fs::create_dir_all(&dir).unwrap();
        let Some(elf) = build(manifest, name) else {
            return;
        };
        std::fs::write(dir.join(format!("{name}.elf")), elf).unwrap();
        let id = format!("{soc}/{name}/run_until");
        let result = run(&id, out.path(), 2000, 1000).unwrap();
        let min = if name == "mdma_loop" { 60.0 } else { 90.0 };
        assert!(match result.path.path {
            Path::Fused(p) => soc == "rp2040" && p == min,
            Path::Batched(p) => soc != "rp2040" && p == min,
            _ => false,
        });
        assert!(result.path.violation().is_none(), "{id}: {:?}", result.path);
        if name != "mdma_loop" {
            let id = format!("{soc}/{name}/step_one");
            let result = run(&id, out.path(), 2000, 1000).unwrap();
            assert!(matches!(result.path.path, Path::StepOne));
            assert_eq!(result.path.count, 0);
        }
    }
}

#[test]
fn spi_i2c_workload_contract() {
    use mimop_icount::workloads::{WARMUP, run};
    use mimop_testkit::firmware::{build_h743_asm, build_m0plus_asm, build_m4_asm};
    let out = mimop_testkit::scratch::ScratchDir::new("icount-spi-i2c");
    for soc in ["stm32f411", "stm32g071", "stm32h743"] {
        let dir = out.path().join(soc);
        std::fs::create_dir_all(&dir).unwrap();
        let build = match soc {
            "stm32f411" => build_m4_asm,
            "stm32h743" => build_h743_asm,
            _ => build_m0plus_asm,
        };
        for name in ["spi_loop", "i2c_loop"] {
            let Some(elf) = build(env!("CARGO_MANIFEST_DIR"), name) else {
                return;
            };
            std::fs::write(dir.join(format!("{name}.elf")), elf).unwrap();
            let id = format!("{soc}/{name}/run_until");
            let measure = || run(&id, out.path(), WARMUP, WARMUP).unwrap();
            let first = measure();
            let replay = measure();
            assert_eq!(first.ticks, WARMUP);
            assert_eq!(first.ticks, replay.ticks);
            assert_eq!(first.path.count, replay.path.count);
            eprintln!("{id}: {:?}", first.path);
            assert!(first.path.violation().is_none(), "{id}: {:?}", first.path);
        }
    }
}

#[test]
fn cold_code() {
    use mimop_icount::workloads::{Path, WARMUP, ids, run};
    use mimop_testkit::firmware::{build_asm, build_m0plus_asm, build_m4_asm};
    let out = mimop_testkit::scratch::ScratchDir::new("icount-cold-code");
    let ids = ids();
    for soc in ["rp2040", "stm32f411", "stm32g071"] {
        let id = format!("{soc}/cold_code/run_until");
        assert!(ids.contains(&id), "{id}");
        let build = match soc {
            "rp2040" => build_asm,
            "stm32f411" => build_m4_asm,
            _ => build_m0plus_asm,
        };
        let Some(elf) = build(env!("CARGO_MANIFEST_DIR"), "cold_code") else {
            continue;
        };
        let loaded = match soc {
            "rp2040" => {
                mimop_rp2040::system::Rp2040System::new()
                    .load_elf(&elf)
                    .unwrap()
                    .bytes_loaded
            }
            "stm32f411" => {
                mimop_stm32f4::system::Stm32f411System::new(None)
                    .load_elf(&elf)
                    .unwrap()
                    .bytes_loaded
            }
            _ => {
                mimop_stm32g071::system::Stm32g071System::new(None)
                    .load_elf(&elf)
                    .unwrap()
                    .bytes_loaded
            }
        };
        assert!(loaded > 8192 && loaded < 32768, "{id}: {loaded}");
        let dir = out.path().join(soc);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("cold_code.elf"), elf).unwrap();
        let result = run(&id, out.path(), WARMUP, WARMUP).unwrap();
        assert!(match result.path.path {
            Path::Fused(90.0) => soc == "rp2040",
            Path::Batched(90.0) => soc != "rp2040",
            _ => false,
        });
        assert!(result.path.violation().is_none(), "{id}: {:?}", result.path);
    }
}

#[test]
fn rp2040_control_blocks() {
    use mimop_icount::workloads::{WARMUP, run};
    let out = mimop_testkit::scratch::ScratchDir::new("icount-blocks");
    let dir = out.path().join("rp2040");
    std::fs::create_dir_all(&dir).unwrap();
    for name in ["dma_blocks2", "dma_blocks4", "dma_scatter", "dma_psm_held"] {
        let Some(elf) = mimop_testkit::firmware::build_c(env!("CARGO_MANIFEST_DIR"), name) else {
            mimop_testkit::toolchain::require_toolchain_or_skip(name);
            return;
        };
        std::fs::write(dir.join(format!("{name}.elf")), elf).unwrap();
        let id = format!("rp2040/{name}/run_until");
        let result = run(&id, out.path(), WARMUP, WARMUP).unwrap();
        assert!(result.path.violation().is_none(), "{id}: {:?}", result.path);
        assert!(
            result.path.count > 0 && result.path.count <= result.ticks,
            "{id}: {:?}",
            result.path
        );
    }
}
