//! Firmware workloads and their emulated drivers. Each run warms up before
//! entering the symbol that bounds Callgrind collection.

use mimop::board::Board;
use mimop::time::Tick;
use mimop_atmega328p::system::Atmega328pSystem;
use mimop_nrf52840_dk::Nrf52840Dk;
use mimop_rp2040::system::Rp2040System;
use mimop_rp2350::system::Rp2350System;
use mimop_stm32f4::f446::Stm32f446System;
use mimop_stm32f4::system::Stm32f411System;
use mimop_stm32f103::system::Stm32f103System;
use mimop_stm32g071::system::Stm32g071System;
use mimop_stm32h743::system::Stm32h743System;
use mimop_stm32l476::gpio::PortId;
use mimop_stm32l476::system::Stm32l476System;
use mimop_testkit::elf_fingerprint as fingerprint;
use mimop_testkit::firmware;
use serde::{Deserialize, Serialize};
use std::path::Path as FilePath;
use std::process::Command;

/// Warmup duration in emulated ticks for either driver.
pub const WARMUP: u64 = 200_000;
/// Default `run_until` duration in emulated ticks.
pub const MEASURED_TICKS: u64 = 2_000_000;
/// Default `step_one` duration in calls.
pub const STEP_CALLS: u64 = 500_000;
// DMA loop fixtures keep a channel active across the measured interval.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", content = "min_pct")]
pub enum Path {
    AvrWindow(f64),
    AvrWindowIo(f64),
    Batched(f64),
    Fused(f64),
    FusedDual(f64),
    PollFastForward(f64),
    SleepFastForward(f64),
    StepOne,
    Any,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PathStats {
    pub path: Path,
    pub counter: String,
    pub count: u64,
    pub ticks: u64,
}
impl PathStats {
    pub fn ratio_pct(&self) -> f64 {
        100.0 * self.count as f64 / self.ticks as f64
    }
    pub fn violation(&self) -> Option<String> {
        let min = match self.path {
            Path::AvrWindow(v)
            | Path::AvrWindowIo(v)
            | Path::Batched(v)
            | Path::Fused(v)
            | Path::FusedDual(v)
            | Path::PollFastForward(v) => v,
            Path::SleepFastForward(v) => v,
            Path::StepOne if self.count != 0 => {
                return Some(format!(
                    "{} moved {} ticks during step_one",
                    self.counter, self.count
                ));
            }
            _ => return None,
        };
        (self.ratio_pct() < min).then(|| {
            format!(
                "{} {:.2}% is below {:.1}%",
                self.counter,
                self.ratio_pct(),
                min
            )
        })
    }
}
#[derive(Clone, Debug)]
pub struct RunResult {
    pub ticks: u64,
    pub firmware: String,
    pub path: PathStats,
}
type Spec = (&'static str, &'static str, &'static str, &'static str, Path);
/// The web sample `dma-cpu-gamepico`, which `web/scripts/build-samples.mjs` builds.
/// It is not part of the default set: name it in `--only`.
pub const DMA_CPU_GAME: &str = "rp2040/dma_cpu_game/run_until";
const EXTERNAL: &[Spec] = &[(
    "rp2040",
    "dma_cpu_game",
    "run_until",
    "external",
    Path::Batched(90.0),
)];
/// Ticks to run before the measurement.
pub fn warmup(id: &str) -> u64 {
    // The game hands over to the DMA after 68 M ticks and draws its menu until 110 M.
    if id == DMA_CPU_GAME {
        125_000_000
    } else {
        WARMUP
    }
}
/// Ticks for `run_until`, calls for `step_one`.
pub fn amount(id: &str) -> u64 {
    match id {
        // Several frames, so that the phase of the first one does not matter.
        DMA_CPU_GAME => 20_000_000,
        _ if id.ends_with("/step_one") => STEP_CALLS,
        _ => MEASURED_TICKS,
    }
}
const SPECS: &[Spec] = &[
    ("ch32x035", "busy_loop", "run_until", "ch32", Path::Any),
    ("ch32x035", "polling", "run_until", "ch32", Path::Any),
    ("nrf52840", "busy_loop", "run_until", "nrf", Path::Any),
    ("nrf52840", "uarte_dma", "run_until", "nrf", Path::Any),
    ("nrf52840", "radio", "run_until", "nrf", Path::Any),
    // Fixed branch loop through the single-core fused quiet-tick loop.
    (
        "rp2040",
        "blink_simple",
        "run_until",
        "asm",
        Path::Fused(90.0),
    ),
    // GPIO toggle and peripheral access.
    (
        "rp2040",
        "blink_toggle",
        "run_until",
        "asm",
        Path::Fused(90.0),
    ),
    // Arithmetic decode and execution.
    ("rp2040", "arith_loop", "run_until", "c", Path::Fused(90.0)),
    // PWM LED fade: wrap IRQ every 262144 ticks, CPU loop otherwise.
    ("rp2040", "pwm_fade", "run_until", "c", Path::Fused(90.0)),
    // Instruction cache misses and decode.
    (
        "rp2040",
        "decode_thrash",
        "run_until",
        "asm",
        Path::Fused(90.0),
    ),
    // Timer interrupt delivery.
    ("rp2040", "timer_irq", "run_until", "asm", Path::Fused(90.0)),
    // A loop that waits for a button.
    (
        "rp2040",
        "gpio_poll",
        "run_until",
        "asm",
        Path::PollFastForward(95.0),
    ),
    // Active PIO state machine and CPU polling.
    ("rp2040", "pio_blink", "run_until", "c", Path::Fused(90.0)),
    // PIO waveform generation and FIFO feed.
    // Debug workload test (1k warmup, 2k measured): 99.60% fast-forwarded;
    // full 2M-tick run: 97.66%.
    (
        "rp2040",
        "pio_ws2812",
        "run_until",
        "c",
        Path::PollFastForward(90.0),
    ),
    // PIO UART transmit and FIFO polling.
    // Debug workload test (1k warmup, 2k measured): 98.90% fast-forwarded;
    // full 2M-tick run: 98.71%.
    (
        "rp2040",
        "pio_uart_tx",
        "run_until",
        "c",
        Path::PollFastForward(90.0),
    ),
    // DMA-paced PIO feed (DREQ_PIO0_TX0) with CPU work between BUSY polls.
    ("rp2040", "dma_ws2812", "run_until", "c", Path::Fused(90.0)),
    (
        "rp2040",
        "dma_blocks2",
        "run_until",
        "c",
        Path::Batched(90.0),
    ),
    (
        "rp2040",
        "dma_blocks4",
        "run_until",
        "c",
        Path::Batched(85.0),
    ),
    (
        "rp2040",
        "dma_scatter",
        "run_until",
        "c",
        Path::Batched(65.0),
    ),
    // Control blocks that run while the PSM holds both processors in reset.
    (
        "rp2040",
        "dma_psm_held",
        "run_until",
        "c",
        Path::Batched(90.0),
    ),
    // Unpaced SRAM-to-SRAM DMA copy restarted forever with CPU work.
    (
        "rp2040",
        "dma_memcpy_loop",
        "run_until",
        "c",
        Path::Fused(90.0),
    ),
    // DREQ-paced DMA to UART0 DR; each DR write escapes the window. The
    // harness drains the TX FIFO after every 1 ms slice, so DMA sends one
    // FIFO's worth per slice and waits on DREQ in the window otherwise.
    // Debug workload test (1k warmup, 2k measured): 98.45% batched.
    (
        "rp2040",
        "dma_uart_tx_loop",
        "run_until",
        "c",
        Path::Batched(90.0),
    ),
    (
        "rp2040",
        "dualcore_compute",
        "run_until",
        "c",
        Path::FusedDual(90.0),
    ),
    (
        "rp2040",
        "dualcore_pio",
        "run_until",
        "c",
        Path::FusedDual(90.0),
    ),
    // Dual-core idle batch scheduling.
    (
        "rp2040",
        "dualcore_idle",
        "run_until",
        "asm",
        Path::FusedDual(90.0),
    ),
    // Dual-core shared-memory contention.
    (
        "rp2040",
        "dualcore_contention",
        "run_until",
        "asm",
        Path::FusedDual(90.0),
    ),
    // PIO UART FSTAT polling on core 0 while core 1 sleeps in WFE: the
    // single-core loop and its poll fast-forward run while core 1 sleeps.
    (
        "rp2040",
        "dualcore_pio_uart",
        "run_until",
        "c",
        Path::PollFastForward(90.0),
    ),
    // Core 0 spins on SIO FIFO_ST (FIFO full) while core 1 sleeps between
    // timer-alarm wake-ups. Full 2M-tick run: 90.46% fast-forwarded (the
    // windows end at each alarm and every BATCH_CAP ticks).
    (
        "rp2040",
        "dualcore_fifo_wait",
        "run_until",
        "c",
        Path::PollFastForward(80.0),
    ),
    // PIO UART FSTAT polling while DMA feeds a WS2812 SM. The GCC spin loop
    // reloads the FSTAT address from a literal pool on every lap. Full
    // 2M-tick run: 97.37% fast-forwarded.
    (
        "rp2040",
        "dma_pio_uart",
        "run_until",
        "c",
        Path::PollFastForward(90.0),
    ),
    // pico-sdk busy_wait_us_32: spin on TIMERAWL - start < 250 between SIO
    // GPIO toggles. TIMER busy-wait fast-forward; full 2M-tick run: 98.40%
    // fast-forwarded (windows end every BATCH_CAP ticks and at each toggle).
    (
        "rp2040",
        "timer_busy_wait",
        "run_until",
        "c",
        Path::PollFastForward(90.0),
    ),
    // 64-bit waits: a TIMELR/TIMEHR latched-pair loop and pico-sdk
    // busy_wait_until (TIMERAWH / TIMERAWL), 250 us each. Full 2M-tick run:
    // 97.96% fast-forwarded.
    (
        "rp2040",
        "timer_busy_wait64",
        "run_until",
        "c",
        Path::PollFastForward(90.0),
    ),
    // GPIO toggle through one-step dispatch.
    ("rp2040", "blink_toggle", "step_one", "asm", Path::StepOne),
    // Arithmetic loop through one-step dispatch.
    ("rp2040", "arith_loop", "step_one", "c", Path::StepOne),
    ("rp2040", "cold_code", "run_until", "asm", Path::Fused(90.0)),
    // Unprivileged code under two MPU regions.
    ("rp2040", "mpu_loop", "run_until", "asm", Path::Fused(90.0)),
    ("rp2040", "mpu_loop", "step_one", "asm", Path::StepOne),
    // RP2350 SIO GPIO through the single-core fused quiet-tick loop.
    (
        "rp2350",
        "blink_sio",
        "run_until",
        "m33_asm",
        Path::Fused(90.0),
    ),
    // blink_sio with 8 MPU regions (region 7 hits): MPU-on fetch and data checks.
    (
        "rp2350",
        "blink_sio_mpu",
        "run_until",
        "m33_asm",
        Path::Fused(90.0),
    ),
    (
        "rp2350",
        "block_thrash",
        "run_until",
        "m33_asm",
        Path::Fused(90.0),
    ),
    (
        "rp2350",
        "call_thrash",
        "run_until",
        "m33_asm",
        Path::Fused(90.0),
    ),
    (
        "rp2350",
        "h3_compute",
        "run_until",
        "hazard3",
        Path::Batched(95.0),
    ),
    (
        "rp2350",
        "h3_poll",
        "run_until",
        "hazard3",
        Path::PollFastForward(75.0),
    ),
    (
        "rp2350",
        "h3_wfi",
        "run_until",
        "hazard3",
        Path::SleepFastForward(95.0),
    ),
    // RP2350 arithmetic decode and execution.
    (
        "rp2350",
        "arith_loop",
        "run_until",
        "m33_c",
        Path::Fused(90.0),
    ),
    // PWM LED fade: wrap IRQ every 262144 ticks, CPU loop otherwise.
    (
        "rp2350",
        "pwm_fade",
        "run_until",
        "m33_c",
        Path::Fused(90.0),
    ),
    (
        "rp2350",
        "fp_loop",
        "run_until",
        "m33_c_hardfp",
        Path::Fused(90.0),
    ),
    // FreeRTOS tasks, queue, timer, IRQs, FP switching and idle WFI; 99.96% batched
    // (1,999,217 of the 2,000,000 measured ticks after the 200,000-tick warmup).
    (
        "rp2350",
        "freertos",
        "run_until",
        "m33_freertos",
        Path::Batched(90.0),
    ),
    // RP2350 LDM / STM block copy and PUSH / POP (16-bit and .W) call frames.
    (
        "rp2350",
        "multiword_loop",
        "run_until",
        "m33_c",
        Path::Fused(90.0),
    ),
    // RP2350 active PIO state machine.
    (
        "rp2350",
        "pio_blink",
        "run_until",
        "m33_c",
        Path::Fused(90.0),
    ),
    // A loop that waits for a button.
    (
        "rp2350",
        "gpio_poll",
        "run_until",
        "m33_asm",
        Path::PollFastForward(95.0),
    ),
    // RP2350 PIO waveform and FIFO feed; the FSTAT poll is fast-forwarded (93% of ticks).
    (
        "rp2350",
        "pio_ws2812",
        "run_until",
        "m33_c",
        Path::PollFastForward(85.0),
    ),
    // RP2350 PIO UART; the FSTAT poll is fast-forwarded (95% of ticks).
    (
        "rp2350",
        "pio_uart_tx",
        "run_until",
        "m33_c",
        Path::PollFastForward(85.0),
    ),
    // RP2350 DMA-paced PIO feed with CPU work between BUSY polls.
    (
        "rp2350",
        "dma_ws2812",
        "run_until",
        "m33_c",
        Path::Fused(90.0),
    ),
    // Debug workload test (1k warmup, 2k measured): 99.90% fused.
    (
        "rp2350",
        "dma_memcpy_loop",
        "run_until",
        "m33_c",
        Path::Fused(90.0),
    ),
    // RP2350 port of rp2040 dma_uart_tx_loop (same 1 ms TX drain).
    // Debug workload test (1k warmup, 2k measured): 98.40% batched.
    (
        "rp2350",
        "dma_uart_tx_loop",
        "run_until",
        "m33_c",
        Path::Batched(90.0),
    ),
    (
        "rp2350",
        "dualcore_compute",
        "run_until",
        "m33_c",
        Path::FusedDual(90.0),
    ),
    (
        "rp2350",
        "dualcore_pio",
        "run_until",
        "m33_c",
        Path::FusedDual(90.0),
    ),
    (
        "rp2350",
        "dualcore_block_thrash",
        "run_until",
        "m33_asm",
        Path::FusedDual(90.0),
    ),
    // RP2350 dual-core idle batch scheduling.
    (
        "rp2350",
        "dualcore_idle",
        "run_until",
        "m33_asm",
        Path::FusedDual(90.0),
    ),
    // RP2350 SIO GPIO through one-step dispatch.
    ("rp2350", "blink_sio", "step_one", "m33_asm", Path::StepOne),
    // RP2350 arithmetic through one-step dispatch.
    ("rp2350", "arith_loop", "step_one", "m33_c", Path::StepOne),
    (
        "rp2350",
        "fp_loop",
        "step_one",
        "m33_c_hardfp",
        Path::StepOne,
    ),
    (
        "stm32f411",
        "spi_loop",
        "run_until",
        "m4_asm",
        Path::PollFastForward(70.0),
    ),
    (
        "stm32f411",
        "i2c_loop",
        "run_until",
        "m4_asm",
        Path::Batched(80.0),
    ),
    // Flash ALU loop isolates the Cortex-M4 instruction path from RTOS activity.
    (
        "stm32f411",
        "busy_loop",
        "run_until",
        "m4_asm",
        Path::Batched(90.0),
    ),
    (
        "stm32f411",
        "busy_loop",
        "step_one",
        "m4_asm",
        Path::StepOne,
    ),
    (
        "stm32f411",
        "cold_code",
        "run_until",
        "m4_asm",
        Path::Batched(90.0),
    ),
    (
        "stm32f411",
        "mpu_loop",
        "run_until",
        "m4_asm",
        Path::Batched(90.0),
    ),
    ("stm32f411", "mpu_loop", "step_one", "m4_asm", Path::StepOne),
    (
        "stm32f411",
        "tim_dma_pwm",
        "run_until",
        "m4_asm",
        Path::Batched(80.0),
    ),
    (
        "stm32f411",
        "adc_scan_trgo",
        "run_until",
        "m4_asm",
        Path::Batched(70.0),
    ),
    (
        "stm32f446",
        "busy_loop",
        "run_until",
        "f446_asm",
        Path::Batched(90.0),
    ),
    (
        "stm32f446",
        "busy_loop",
        "step_one",
        "f446_asm",
        Path::StepOne,
    ),
    (
        "stm32f446",
        "mpu_loop",
        "run_until",
        "f446_asm",
        Path::Batched(90.0),
    ),
    (
        "stm32f446",
        "mpu_loop",
        "step_one",
        "f446_asm",
        Path::StepOne,
    ),
    (
        "stm32l476",
        "busy_loop",
        "run_until",
        "l476_asm",
        Path::Batched(90.0),
    ),
    (
        "stm32l476",
        "busy_loop",
        "step_one",
        "l476_asm",
        Path::StepOne,
    ),
    (
        "stm32l476",
        "mpu_loop",
        "run_until",
        "l476_asm",
        Path::Batched(90.0),
    ),
    (
        "stm32l476",
        "mpu_loop",
        "step_one",
        "l476_asm",
        Path::StepOne,
    ),
    (
        "stm32l476",
        "call_loop",
        "run_until",
        "l476_asm",
        Path::Batched(90.0),
    ),
    (
        "stm32l476",
        "hello_sleep",
        "run_until",
        "l476_asm",
        Path::SleepFastForward(95.0),
    ),
    (
        "stm32l476",
        "stop2_wake",
        "run_until",
        "l476_asm",
        Path::SleepFastForward(95.0),
    ),
    (
        "stm32l476",
        "freertos",
        "run_until",
        "m4_freertos",
        Path::SleepFastForward(80.0),
    ),
    (
        "stm32l476",
        "embassy_blinky",
        "run_until",
        "l476_embassy",
        Path::SleepFastForward(95.0),
    ),
    (
        "stm32l476",
        "hal_serial",
        "run_until",
        "l476_hal",
        Path::Any,
    ),
    (
        "stm32g071",
        "spi_loop",
        "run_until",
        "m0plus_asm",
        Path::Batched(80.0),
    ),
    (
        "stm32g071",
        "i2c_loop",
        "run_until",
        "m0plus_asm",
        Path::Batched(80.0),
    ),
    (
        "stm32g071",
        "busy_loop",
        "run_until",
        "m0plus_asm",
        Path::Batched(90.0),
    ),
    (
        "stm32g071",
        "busy_loop",
        "step_one",
        "m0plus_asm",
        Path::StepOne,
    ),
    (
        "stm32g071",
        "call_loop",
        "run_until",
        "m0plus_asm",
        Path::Batched(90.0),
    ),
    (
        "stm32g071",
        "cold_code",
        "run_until",
        "m0plus_asm",
        Path::Batched(90.0),
    ),
    // Unprivileged code under two MPU regions.
    (
        "stm32g071",
        "mpu_loop",
        "run_until",
        "m0plus_asm",
        Path::Batched(90.0),
    ),
    (
        "stm32g071",
        "mpu_loop",
        "step_one",
        "m0plus_asm",
        Path::StepOne,
    ),
    // Full 2M-tick native run after 200k warmup: 99.925% fast-forwarded.
    (
        "stm32g071",
        "hello_sleep",
        "run_until",
        "m0plus_asm",
        Path::SleepFastForward(95.0),
    ),
    (
        "stm32g071",
        "freertos",
        "run_until",
        "m0_freertos",
        Path::SleepFastForward(80.0),
    ),
    (
        "stm32g071",
        "hal_blinky_timer",
        "run_until",
        "g071_hal",
        Path::Any,
    ),
    (
        "stm32g071",
        "embassy_blinky",
        "run_until",
        "g071_embassy",
        Path::SleepFastForward(95.0),
    ),
    // SysTick/PendSV interrupt the idle task's WFI sleep. Full 2M-tick native
    // run after 200k warmup: 97.16% fast-forwarded.
    (
        "stm32f411",
        "freertos",
        "run_until",
        "m4_freertos",
        Path::SleepFastForward(80.0),
    ),
    (
        "stm32f446",
        "freertos",
        "run_until",
        "m4_freertos",
        Path::SleepFastForward(80.0),
    ),
    // TIM5 polling delay after HAL clock and GPIO initialization.
    (
        "stm32f411",
        "hal_tim_delay",
        "run_until",
        "f411_hal",
        Path::PollFastForward(90.0),
    ),
    // SysTick COUNTFLAG polling in stm32f4xx-hal delay-syst-blinky.
    (
        "stm32f411",
        "hal_syst_delay",
        "run_until",
        "f411_hal_syst",
        Path::PollFastForward(90.0),
    ),
    // TIM4 time driver and WFE after Embassy initialization.
    (
        "stm32f411",
        "embassy_blinky",
        "run_until",
        "f411_embassy",
        Path::SleepFastForward(95.0),
    ),
    (
        "stm32f446",
        "embassy_blinky",
        "run_until",
        "f446_embassy",
        Path::SleepFastForward(95.0),
    ),
    // Blue Pill flash ALU loop through both Cortex-M3 drivers.
    (
        "stm32f103",
        "busy_loop",
        "run_until",
        "m3_asm",
        Path::Batched(90.0),
    ),
    (
        "stm32f103",
        "busy_loop",
        "step_one",
        "m3_asm",
        Path::StepOne,
    ),
    // SysTick COUNTFLAG polling after the UART greeting. Native 2M-tick
    // run after 200k warmup: 99.30% poll fast-forwarded.
    (
        "stm32f103",
        "blink_systick",
        "run_until",
        "m3_asm",
        Path::PollFastForward(90.0),
    ),
    // At 72 MHz, SysTick interrupts wake WFI. Native 2M-tick run after
    // 200k warmup: 99.83% sleep fast-forwarded.
    (
        "stm32f103",
        "clock72_irq",
        "run_until",
        "m3_asm",
        Path::SleepFastForward(95.0),
    ),
    // The idle hook sleeps between SysTick interrupts while RX waits for input.
    (
        "stm32f103",
        "freertos",
        "run_until",
        "m3_freertos",
        Path::SleepFastForward(80.0),
    ),
    // TIM2 compare edges interrupt fast-forward before each update IRQ.
    (
        "stm32f103",
        "tim_pwm",
        "run_until",
        "m3_asm",
        Path::SleepFastForward(75.0),
    ),
    (
        "stm32h743",
        "spi_loop",
        "run_until",
        "m7_asm",
        Path::PollFastForward(70.0),
    ),
    (
        "stm32h743",
        "i2c_loop",
        "run_until",
        "m7_asm",
        Path::Batched(80.0),
    ),
    // Keep the H743 ALU baseline independent of the paired DTCM workloads.
    (
        "stm32h743",
        "busy_loop",
        "run_until",
        "m7_asm",
        Path::Batched(90.0),
    ),
    (
        "stm32h743",
        "busy_loop",
        "step_one",
        "m7_asm",
        Path::StepOne,
    ),
    (
        "stm32h743",
        "mem_loop",
        "run_until",
        "m7_asm",
        Path::Batched(90.0),
    ),
    ("stm32h743", "mem_loop", "step_one", "m7_asm", Path::StepOne),
    (
        "stm32h743",
        "mpu_loop",
        "run_until",
        "m7_asm",
        Path::Batched(90.0),
    ),
    ("stm32h743", "mpu_loop", "step_one", "m7_asm", Path::StepOne),
    // Consecutive channel register writes end single-instruction batches.
    (
        "stm32h743",
        "mdma_loop",
        "run_until",
        "m7_asm",
        Path::Batched(60.0),
    ),
    (
        "stm32h743",
        "fp64_loop",
        "run_until",
        "m7_asm",
        Path::Batched(90.0),
    ),
    // PLL1 at 400 MHz, with SysTick waking WFI every millisecond.
    (
        "stm32h743",
        "clock400_systick",
        "run_until",
        "m7_asm",
        Path::SleepFastForward(95.0),
    ),
    (
        "stm32h743",
        "freertos",
        "run_until",
        "m7_freertos",
        Path::SleepFastForward(80.0),
    ),
    (
        "stm32h743",
        "stop_wake",
        "run_until",
        "m7_asm",
        Path::SleepFastForward(70.0),
    ),
    // stm32h7xx-hal blinky polls SysTick COUNTFLAG during its delay.
    (
        "stm32h743",
        "hal_blinky",
        "run_until",
        "h743_hal",
        Path::PollFastForward(90.0),
    ),
    // AVR GPIO loop and batched execution.
    (
        "atmega328p",
        "blink",
        "run_until",
        "avr_asm",
        Path::AvrWindow(50.0),
    ),
    // Dense Timer0 IRQ every 11 cycles: run_until falls back to step_one.
    (
        "atmega328p",
        "timer0_irq",
        "run_until",
        "avr_asm",
        Path::Any,
    ),
    // Dense Timer1 IRQ every 11 cycles: run_until falls back to step_one.
    (
        "atmega328p",
        "timer1_irq",
        "run_until",
        "avr_asm",
        Path::Any,
    ),
    // Sparse Arduino-style Timer0 overflow and Timer1 compare interrupts exercise CPU windows.
    (
        "atmega328p",
        "millis_compute",
        "run_until",
        "avr_asm",
        Path::AvrWindow(65.0),
    ),
    // analogRead() polling with CPU work during each ADC conversion.
    (
        "atmega328p",
        "adc_compute",
        "run_until",
        "avr_asm",
        Path::AvrWindowIo(4.0),
    ),
    // AVR GPIO through one-step dispatch.
    ("atmega328p", "blink", "step_one", "avr_asm", Path::StepOne),
];
/// All workload IDs in gate order.
pub fn ids() -> Vec<String> {
    SPECS
        .iter()
        .map(|(soc, name, driver, _, _)| format!("{soc}/{name}/{driver}"))
        .collect()
}
/// Build every distinct firmware fixture.
pub fn build_all(out: &FilePath) -> Result<(), String> {
    let mut built = std::collections::BTreeSet::new();
    for &(soc, name, _, kind, _) in SPECS {
        if !built.insert((soc, name)) {
            continue;
        }
        if matches!(
            kind,
            "m33_freertos" | "m7_freertos" | "m4_freertos" | "m3_freertos" | "m0_freertos"
        ) && !FilePath::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../third_party/freertos-kernel/tasks.c")
            .exists()
        {
            return Err(format!(
                "missing FreeRTOS-Kernel submodule for {soc}/{name}: run `git submodule update --init third_party/freertos-kernel`"
            ));
        }
        if (kind == "f411_hal" || kind == "f411_hal_syst")
            && !FilePath::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../third_party/stm32f4xx-hal/examples/blinky-timer-irq.rs")
                .exists()
        {
            return Err(format!(
                "missing third_party/stm32f4xx-hal submodule for {soc}/{name}: run `git submodule update --init third_party/stm32f4xx-hal`"
            ));
        }
        if kind == "l476_hal"
            && !FilePath::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../third_party/stm32l4xx-hal/examples/serial.rs")
                .exists()
        {
            return Err(format!(
                "missing third_party/stm32l4xx-hal submodule for {soc}/{name}: run `git submodule update --init third_party/stm32l4xx-hal`"
            ));
        }
        if kind == "g071_hal"
            && !FilePath::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../third_party/stm32g0xx-hal/examples/blinky_timer.rs")
                .exists()
        {
            return Err(format!(
                "missing third_party/stm32g0xx-hal submodule for {soc}/{name}"
            ));
        }
        if kind == "h743_hal"
            && !FilePath::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../third_party/stm32h7xx-hal/examples/blinky.rs")
                .exists()
        {
            return Err(format!(
                "missing third_party/stm32h7xx-hal submodule for {soc}/{name}"
            ));
        }
        let path = out.join(soc).join(format!("{name}.elf"));
        let manifest = env!("CARGO_MANIFEST_DIR");
        let elf = std::panic::catch_unwind(|| match kind {
            "asm" => firmware::build_asm(manifest, name),
            "c" => firmware::build_c(manifest, name),
            "hazard3" => {
                let code = std::fs::read_to_string(
                    FilePath::new(manifest).join(format!("../firmware/hazard3/{name}.s")),
                )
                .unwrap();
                mimop_testkit::hazard3::assemble(0x10000000, &code)
            }
            "m33_asm" => firmware::build_m33_asm(manifest, name),
            "m33_c" => firmware::build_m33_c(manifest, name),
            "m33_c_hardfp" => firmware::build_m33_c_hardfp(manifest, name),
            "m33_freertos" => firmware::build_rp2350_freertos(manifest),
            "m3_asm" => firmware::build_m3_asm(
                manifest,
                match name {
                    "blink_systick" => "hello",
                    "clock72_irq" => "clock72",
                    _ => name,
                },
            ),
            "m4_asm" => firmware::build_m4_asm(manifest, name),
            "f446_asm" => firmware::build_f446_asm(manifest, name),
            "l476_asm" => firmware::build_l476_asm(
                manifest,
                match name {
                    "hello_sleep" => "hello",
                    "stop2_wake" => "stop2",
                    _ => name,
                },
            ),
            "m7_asm" => firmware::build_h743_asm(manifest, name),
            "m7_freertos" => firmware::build_h743_freertos(manifest),
            "h743_hal" => firmware::build_h743_hal(manifest).map(|elves| elves.blinky),
            "m0plus_asm" => firmware::build_m0plus_asm(
                manifest,
                if name == "hello_sleep" { "hello" } else { name },
            ),
            "m3_freertos" => firmware::build_f103_freertos(manifest),
            "m4_freertos" if soc == "stm32l476" => firmware::build_l476_freertos(manifest),
            "l476_hal" => firmware::build_l476_hal(manifest).map(|elves| elves.serial),
            "l476_embassy" => firmware::build_l476_embassy(manifest).map(|elves| elves.blinky),
            "m4_freertos" if soc == "stm32f446" => firmware::build_f446_freertos(manifest),
            "m4_freertos" => firmware::build_f411_freertos(manifest),
            "m0_freertos" => firmware::build_g071_freertos(manifest),
            "g071_hal" => firmware::build_g071_hal(manifest).map(|elves| elves.blinky_timer),
            "g071_embassy" => firmware::build_g071_embassy(manifest).map(|elves| elves.blinky),
            "f411_hal" => firmware::build_f411_hal(manifest).map(|elves| elves.delay_timer_blinky),
            "f411_hal_syst" => {
                firmware::build_f411_hal(manifest).map(|elves| elves.delay_syst_blinky)
            }
            "f411_embassy" => firmware::build_f411_embassy(manifest).map(|elves| elves.blinky),
            "f446_embassy" => firmware::build_f446_embassy(manifest).map(|elves| elves.blinky),
            "nrf" | "ch32" => {
                let rv = soc == "ch32x035";
                let dir = mimop_testkit::scratch::ScratchDir::new(soc);
                let file = dir.path().join("main.elf");
                let status = Command::new(if rv { "clang" } else { "arm-none-eabi-gcc" })
                    .args(if rv {
                        &[
                            "--target=riscv32",
                            "-fuse-ld=lld",
                            "-march=rv32imac",
                            "-nostdlib",
                            "-Wl,-N,--image-base=0,-Ttext=0",
                        ][..]
                    } else {
                        &[
                            "-mcpu=cortex-m4",
                            "-mthumb",
                            "-nostdlib",
                            "-Wl,-Ttext=0,-e,0",
                        ][..]
                    })
                    .arg(format!("-D{name}"))
                    .arg(FilePath::new(manifest).join(format!("../firmware/{soc}.S")))
                    .arg("-o")
                    .arg(&file)
                    .status()
                    .ok()?;
                assert!(status.success());
                std::fs::read(file).ok()
            }
            "avr_asm" => firmware::build_avr_asm(manifest, name),
            _ => unreachable!(),
        })
        .map_err(|panic| {
            let message = panic
                .downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| panic.downcast_ref::<&str>().copied())
                .unwrap_or("firmware builder panicked");
            format!("{soc}/{name}: {message}")
        })?
        .ok_or_else(|| {
            format!(
                "missing toolchain for {soc}/{name}: {}",
                if soc == "atmega328p" {
                    "clang with AVR target and avr-ld"
                } else if kind == "hazard3" {
                    "clang with RISC-V target and ld.lld"
                } else if kind == "m3_asm" {
                    "arm-none-eabi GCC, assembler and linker for Cortex-M3"
                } else if matches!(
                    kind,
                    "f411_hal"
                        | "f411_hal_syst"
                        | "f411_embassy"
                        | "f446_embassy"
                        | "l476_hal"
                        | "l476_embassy"
                        | "h743_hal"
                ) {
                    "thumbv7em-none-eabihf rust-std"
                } else {
                    "arm-none-eabi assembler/linker/GCC"
                }
            )
        })?;
        std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
        std::fs::write(path, elf).map_err(|e| e.to_string())?;
    }
    // Only perf/speed.mjs runs this one.
    let load = firmware::build_rp2350_freertos_load(env!("CARGO_MANIFEST_DIR"))
        .ok_or("missing toolchain for rp2350/freertos_load")?;
    std::fs::write(out.join("rp2350/freertos_load.elf"), load).map_err(|e| e.to_string())?;
    let versions: Vec<String> = ["arm-none-eabi-gcc", "arm-none-eabi-as", "clang", "avr-ld"]
        .into_iter()
        .filter_map(|tool| {
            let output = Command::new(tool).arg("--version").output().ok()?;
            if !output.status.success() {
                return None;
            }
            String::from_utf8(output.stdout)
                .ok()?
                .lines()
                .next()
                .map(str::to_owned)
        })
        .collect();
    std::fs::write(out.join("toolchains.txt"), versions.join("\n") + "\n")
        .map_err(|e| e.to_string())?;
    Ok(())
}

const WAKE_PERIOD: u64 = 40_000;

enum System {
    Rp2040(Box<Rp2040System>),
    Rp2350(Box<Rp2350System>),
    Stm32f103(Box<Stm32f103System>),
    Stm32f411(Box<Stm32f411System>),
    Stm32f446(Box<Stm32f446System>),
    Stm32h743(Box<Stm32h743System>),
    Ch32(Box<mimop_ch32x035::System>),
    Nrf(Box<Nrf52840Dk>),
    Stm32g071(Box<Stm32g071System>),
    Stm32l476(Box<Stm32l476System>),
    Avr(Box<Atmega328pSystem>),
}
/// Emulator state passed through the measured call boundary.
pub struct WorkloadState {
    system: System,
    step_one: bool,
    amount: u64,
    uart_tx_drain: bool,
    stop2_wake: bool,
}
impl WorkloadState {
    fn path_count(&self, path: Path) -> (&'static str, u64) {
        match (&self.system, path) {
            (System::Avr(s), Path::AvrWindowIo(_)) => {
                ("window_io_accesses/cycles", s.window_io_accesses())
            }
            (System::Avr(s), _) => ("window_insns/cycles", s.window_insns()),
            (System::Rp2040(s), Path::FusedDual(_)) => {
                ("fused_dual_ticks/ticks", s.fused_dual_ticks())
            }
            (System::Rp2040(s), Path::Fused(_)) => ("fused_ticks/ticks", s.fused_ticks()),
            (System::Rp2040(s), Path::PollFastForward(_)) => {
                ("poll_ff_ticks/ticks", s.poll_ff_ticks())
            }
            (System::Rp2350(s), Path::SleepFastForward(_)) => {
                ("asleep_skipped_ticks/ticks", s.asleep_skipped_ticks())
            }
            (System::Rp2350(s), Path::FusedDual(_)) => {
                ("fused_dual_ticks/ticks", s.fused_dual_ticks())
            }
            (System::Rp2350(s), Path::Fused(_)) => ("fused_ticks/ticks", s.fused_ticks()),
            (System::Rp2350(s), Path::PollFastForward(_)) => {
                ("poll_ff_ticks/ticks", s.poll_ff_ticks())
            }
            (System::Stm32l476(s), Path::SleepFastForward(_)) => {
                ("sleep_ff_ticks/ticks", s.sleep_ff_ticks())
            }
            (System::Stm32l476(s), _) => ("batched_ticks/ticks", s.batched_ticks()),
            (System::Stm32g071(s), Path::SleepFastForward(_)) => {
                ("sleep_ff_ticks/ticks", s.sleep_ff_ticks())
            }
            (System::Ch32(s), _) => ("executed ticks", s.now),
            (System::Nrf(s), _) => ("executed ticks", s.current_tick().0),
            (System::Stm32g071(s), _) => ("batched_ticks/ticks", s.batched_ticks()),
            (System::Stm32f103(s), Path::SleepFastForward(_)) => {
                ("sleep_ff_ticks/ticks", s.sleep_ff_ticks())
            }
            (System::Stm32f103(s), Path::PollFastForward(_)) => {
                ("poll_ff_ticks/ticks", s.poll_ff_ticks())
            }
            (System::Stm32f103(s), _) => ("batched_ticks/ticks", s.batched_ticks()),
            (System::Stm32f411(s), Path::SleepFastForward(_)) => {
                ("sleep_ff_ticks/ticks", s.sleep_ff_ticks())
            }
            (System::Stm32f411(s), Path::PollFastForward(_)) => {
                ("poll_ff_ticks/ticks", s.poll_ff_ticks())
            }
            (System::Stm32f411(s), _) => ("batched_ticks/ticks", s.batched_ticks()),
            (System::Stm32f446(s), Path::SleepFastForward(_)) => {
                ("sleep_ff_ticks/ticks", s.sleep_ff_ticks())
            }
            (System::Stm32f446(s), Path::PollFastForward(_)) => {
                ("poll_ff_ticks/ticks", s.poll_ff_ticks())
            }
            (System::Stm32f446(s), _) => ("batched_ticks/ticks", s.batched_ticks()),
            (System::Stm32h743(s), Path::SleepFastForward(_)) => {
                ("sleep_ff_ticks/ticks", s.sleep_ff_ticks())
            }
            (System::Stm32h743(s), Path::PollFastForward(_)) => {
                ("poll_ff_ticks/ticks", s.poll_ff_ticks())
            }
            (System::Stm32h743(s), _) => ("batched_ticks/ticks", s.batched_ticks()),
            (System::Rp2040(s), Path::StepOne) => (
                "batched+fused_ticks/ticks",
                s.batched_ticks() + s.fused_ticks() + s.fused_dual_ticks(),
            ),
            (System::Rp2040(s), _) => ("batched_ticks/ticks", s.batched_ticks()),
            (System::Rp2350(s), Path::StepOne) => (
                "batched+fused_ticks/ticks",
                s.batched_ticks() + s.fused_ticks() + s.fused_dual_ticks(),
            ),
            (System::Rp2350(s), _) => ("batched_ticks/ticks", s.batched_ticks()),
        }
    }
    fn tick(&self) -> u64 {
        match &self.system {
            System::Rp2040(s) => s.current_tick.0,
            System::Rp2350(s) => s.current_tick().0,
            System::Stm32f103(s) => s.current_tick().0,
            System::Stm32f411(s) => s.current_tick().0,
            System::Stm32f446(s) => s.current_tick().0,
            System::Stm32h743(s) => s.current_tick().0,
            System::Ch32(s) => s.now,
            System::Nrf(s) => s.current_tick().0,
            System::Stm32g071(s) => s.current_tick().0,
            System::Stm32l476(s) => s.current_tick().0,
            System::Avr(s) => s.current_tick.0,
        }
    }
    fn halted(&self) -> bool {
        match &self.system {
            System::Rp2040(s) => s.is_halted(),
            System::Rp2350(s) => s.is_halted(),
            System::Stm32f103(s) => s.halt_reason().is_some(),
            System::Stm32f411(s) => s.halt_reason().is_some(),
            System::Stm32f446(s) => s.halt_reason().is_some(),
            System::Stm32h743(s) => s.halt_reason().is_some(),
            System::Ch32(_) => false,
            System::Nrf(s) => s.is_halted(),
            System::Stm32g071(s) => s.is_halted(),
            System::Stm32l476(s) => s.is_halted(),
            System::Avr(s) => s.is_halted(),
        }
    }
    fn run_slices(&mut self, amount: u64) {
        let end = self.tick().saturating_add(amount);
        while self.tick() < end && !self.halted() {
            // PL011 keeps TX bytes until the host consumes them. A UART DMA
            // fixture drains the TX FIFO after every 1 ms slice, as the web
            // frontend does, so its DREQ reasserts each slice.
            let slice = match &self.system {
                System::Rp2040(_) => 125_000,
                System::Rp2350(_) => 150_000,
                System::Stm32f103(_) => 8_000,
                System::Stm32f411(_) => 16_000,
                System::Stm32f446(_) => 16_000,
                System::Stm32h743(_) if self.stop2_wake => WAKE_PERIOD - self.tick() % WAKE_PERIOD,
                System::Stm32h743(_) => 64_000,
                System::Ch32(_) => 48000,
                System::Nrf(_) => 64000,
                System::Stm32g071(_) => 16_000,
                System::Stm32l476(_) if self.stop2_wake => WAKE_PERIOD - self.tick() % WAKE_PERIOD,
                System::Stm32l476(_) => 4_000,
                System::Avr(_) => 16_000,
            };
            let next = self.tick().saturating_add(slice).min(end);
            match &mut self.system {
                System::Rp2040(s) => s.run_until(Tick(next)),
                System::Rp2350(s) => s.run_until(Tick(next)),
                System::Stm32f103(s) => s.run_until(Tick(next)),
                System::Stm32f411(s) => s.run_until(Tick(next)),
                System::Stm32f446(s) => s.run_until(Tick(next)),
                System::Stm32h743(s) => {
                    s.run_until(Tick(next));
                    if self.stop2_wake && next.is_multiple_of(WAKE_PERIOD) {
                        s.bus_mut()
                            .gpio_mut(mimop_stm32h743::gpio::PortId::C)
                            .set_external(13, Some(false));
                        s.bus_mut()
                            .gpio_mut(mimop_stm32h743::gpio::PortId::C)
                            .set_external(13, Some(true));
                        s.sample_gpio_inputs();
                    }
                }
                System::Ch32(s) => s.run_until(next).expect("CH32 benchmark failed"),
                System::Nrf(s) => s.run_until(Tick(next)),
                System::Stm32g071(s) => s.run_until(Tick(next)),
                System::Stm32l476(s) => {
                    s.run_until(Tick(next));
                    if self.stop2_wake && next.is_multiple_of(WAKE_PERIOD) {
                        // EXTI13 latches the falling edge even if B1 is released before exception entry.
                        s.bus_mut().set_external(PortId::C, 13, Some(false));
                        s.bus_mut().set_external(PortId::C, 13, Some(true));
                        s.bus_mut().take_tx_on_pin(PortId::A, 2);
                    }
                }
                System::Avr(s) => s.run_until(Tick(next)),
            }
            if self.uart_tx_drain {
                match &mut self.system {
                    System::Rp2040(s) => {
                        s.periph.uart0.drain_tx();
                    }
                    System::Rp2350(s) => {
                        s.periph.uart0.drain_tx();
                    }
                    System::Avr(_) => unreachable!(),
                    System::Stm32f103(_) => unreachable!(),
                    System::Stm32f411(_) => unreachable!(),
                    System::Stm32f446(_) => unreachable!(),
                    System::Stm32h743(_) => unreachable!(),
                    System::Ch32(_) | System::Nrf(_) => unreachable!(),
                    System::Stm32g071(_) => unreachable!(),
                    System::Stm32l476(_) => unreachable!(),
                }
            }
        }
    }
    fn steps(&mut self, count: u64) {
        // Dispatch once per call, not per step: the per-step cost then
        // measures only the SoC's step_one, independent of how many SoCs the
        // harness knows about.
        match &mut self.system {
            System::Rp2040(s) => {
                for _ in 0..count {
                    if s.is_halted() {
                        break;
                    }
                    s.step_one();
                }
            }
            System::Rp2350(s) => {
                for _ in 0..count {
                    if s.is_halted() {
                        break;
                    }
                    s.step_one();
                }
            }
            System::Stm32l476(s) => {
                for _ in 0..count {
                    if s.is_halted() {
                        break;
                    }
                    s.step_one();
                }
            }
            System::Ch32(_) | System::Nrf(_) => unreachable!(),
            System::Stm32g071(s) => {
                for _ in 0..count {
                    if s.is_halted() {
                        break;
                    }
                    s.step_one();
                }
            }
            System::Stm32f103(s) => {
                for _ in 0..count {
                    if s.halt_reason().is_some() {
                        break;
                    }
                    s.step_one();
                }
            }
            System::Stm32f411(s) => {
                for _ in 0..count {
                    if s.halt_reason().is_some() {
                        break;
                    }
                    s.step_one();
                }
            }
            System::Stm32f446(s) => {
                for _ in 0..count {
                    if s.halt_reason().is_some() {
                        break;
                    }
                    s.step_one();
                }
            }
            System::Stm32h743(s) => {
                for _ in 0..count {
                    if s.halt_reason().is_some() {
                        break;
                    }
                    s.step_one();
                }
            }
            System::Avr(s) => {
                for _ in 0..count {
                    if s.is_halted() {
                        break;
                    }
                    s.step_one();
                }
            }
        }
    }
    fn drive(&mut self, amount: u64) {
        if self.step_one {
            self.steps(amount);
        } else {
            self.run_slices(amount);
        }
    }
}
/// Drive the measured region; Callgrind toggles collection on this symbol.
#[inline(never)]
#[unsafe(no_mangle)]
pub extern "Rust" fn mimop_icount_measured(state: &mut WorkloadState) {
    let state = std::hint::black_box(state);
    state.drive(state.amount);
    std::hint::black_box(state.tick());
}
/// Warm up and run one workload; `amount` means ticks for `run_until`, calls for `step_one`.
pub fn run(id: &str, fw_dir: &FilePath, amount: u64, warmup: u64) -> Result<RunResult, String> {
    let &(soc, name, driver, _, path) = SPECS
        .iter()
        .chain(EXTERNAL)
        .find(|&&(soc, name, driver, _, _)| format!("{soc}/{name}/{driver}") == id)
        .ok_or_else(|| format!("unknown workload: {id}"))?;
    let elf = std::fs::read(fw_dir.join(soc).join(format!("{name}.elf")))
        .map_err(|e| format!("{id}: {e}"))?;
    let fingerprint = fingerprint::loaded_elf(&elf).map_err(|e| format!("{id}: {e}"))?;
    let system = match soc {
        "rp2040" => {
            let mut s = Rp2040System::new();
            // As the project file of the sample does.
            s.fix_sys_clock(id == DMA_CPU_GAME);
            s.load_elf(&elf).map_err(|e| format!("{e:?}"))?;
            System::Rp2040(Box::new(s))
        }
        "rp2350" => {
            let mut s = Rp2350System::new();
            s.load_elf(&elf).map_err(|e| format!("{e:?}"))?;
            System::Rp2350(Box::new(s))
        }
        "stm32l476" => {
            let mut s = Stm32l476System::new(true);
            s.load_elf(&elf).map_err(|e| format!("{e:?}"))?;
            if name == "stop2_wake" {
                s.bus_mut().set_external(PortId::C, 13, Some(true));
            }
            System::Stm32l476(Box::new(s))
        }
        "ch32x035" => System::Ch32(Box::new(mimop_ch32x035::System::load(&elf)?)),
        "nrf52840" => {
            let mut s = Nrf52840Dk::new();
            s.load_elf(&elf)?;
            System::Nrf(Box::new(s))
        }
        "stm32g071" => {
            let mut s = Stm32g071System::new(None);
            s.load_elf(&elf).map_err(|e| format!("{e:?}"))?;
            use mimop_stm32g071::{
                i2c::{I2cComponent, I2cId},
                spi::{SpiComponent, SpiId},
            };
            if name == "spi_loop" {
                s.attach_spi_component(SpiId::Spi1, SpiComponent::Loopback, None);
            } else if name == "i2c_loop" {
                s.attach_i2c_component(I2cId::I2c1, I2cComponent::eeprom24(0x50, 256, 8, 1));
            }
            System::Stm32g071(Box::new(s))
        }
        "stm32f103" => {
            let mut s = Stm32f103System::new(Some(8_000_000));
            s.load_elf(&elf).map_err(|e| format!("{e:?}"))?;
            System::Stm32f103(Box::new(s))
        }
        "stm32f411" => {
            let mut s = Stm32f411System::new(None);
            s.load_elf(&elf).map_err(|e| format!("{e:?}"))?;
            use mimop_stm32f4::{
                i2c::{I2cComponent, I2cId},
                spi::{SpiComponent, SpiId},
            };
            if name == "spi_loop" {
                s.attach_spi_component(SpiId::One, SpiComponent::Loopback, None);
            } else if name == "i2c_loop" {
                s.attach_i2c_component(I2cId::One, I2cComponent::eeprom24(0x50, 256, 8, 1));
            }
            if name == "adc_scan_trgo" {
                s.bus_mut().set_analog_input(0, Some(825));
                s.bus_mut().set_analog_input(1, Some(1650));
                s.bus_mut().set_analog_input(4, Some(3300));
            }
            System::Stm32f411(Box::new(s))
        }
        "stm32f446" => {
            let mut s = Stm32f446System::new(None);
            s.load_elf(&elf).map_err(|e| format!("{e:?}"))?;
            System::Stm32f446(Box::new(s))
        }
        "stm32h743" => {
            let mut s = Stm32h743System::with_oscillators(Some(8_000_000), true, 32_768);
            s.load_elf(&elf).map_err(|e| format!("{e:?}"))?;
            use mimop_stm32h743::{
                i2c::{I2cComponent, I2cId},
                spi::{SpiComponent, SpiId},
            };
            if name == "spi_loop" {
                s.attach_spi_component(SpiId::Spi4, SpiComponent::Loopback, None);
            } else if name == "i2c_loop" {
                s.attach_i2c_component(I2cId::I2c1, I2cComponent::eeprom24(0x50, 256, 8, 1));
            }
            System::Stm32h743(Box::new(s))
        }
        _ => {
            let mut s = Atmega328pSystem::new();
            s.load_elf(&elf).map_err(|e| format!("{e:?}"))?;
            System::Avr(Box::new(s))
        }
    };
    let mut state = WorkloadState {
        system,
        step_one: driver == "step_one",
        amount,
        stop2_wake: name == "stop2_wake" || name == "stop_wake",
        uart_tx_drain: name == "dma_uart_tx_loop",
    };
    // Warmup is specified in elapsed ticks even for the step_one driver.
    if state.step_one {
        let end = state.tick().saturating_add(warmup);
        while state.tick() < end && !state.halted() {
            state.steps(1);
        }
    } else {
        state.run_slices(warmup);
    }
    if state.halted() {
        return Err(format!("{id}: halted during warmup"));
    }
    // These fixtures increment R7 only after a verified round trip.
    let rounds = |state: &WorkloadState| match (&state.system, name) {
        (System::Stm32h743(s), "spi_loop" | "i2c_loop") => Some(s.cpu().r[7]),
        (System::Stm32f411(s), "spi_loop" | "i2c_loop") => Some(s.cpu().r[7]),
        (System::Stm32g071(s), "spi_loop" | "i2c_loop") => Some(s.cpu().r[7]),
        _ => None,
    };
    let warmed = rounds(&state);
    if warmup >= WARMUP && warmed == Some(0) {
        return Err(format!("{id}: no completed round trip during warmup"));
    }
    let start = state.tick();
    let before = state.path_count(path);
    mimop_icount_measured(&mut state);
    let elapsed = state.tick() - start;
    if state.halted() {
        return Err(format!("{id}: halted during measurement"));
    }
    if elapsed >= WARMUP && warmed.is_some() && warmed == rounds(&state) {
        return Err(format!("{id}: no completed round trip during measurement"));
    }
    if elapsed == 0 {
        return Err(format!("{id}: no elapsed ticks"));
    }
    let (counter, count) = state.path_count(path);
    Ok(RunResult {
        ticks: elapsed,
        firmware: fingerprint,
        path: PathStats {
            path,
            counter: counter.to_owned(),
            count: count - before.1,
            ticks: elapsed,
        },
    })
}
