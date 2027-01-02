//! RP2350 SoC top-level system.
//!
//! Direct ELF images select the architecture of both sockets.
//! See DESIGN.md §§10.9 and 10.12.

mod block_bus;
mod dual_quantum;
mod frame_bus;
pub(crate) mod gate;
mod gpio_access;
mod observe;
mod pio_v1;
mod riscv;
use mimop::board::UartRxAccept;
use mimop::bus::{AccessWidth, BusAccessKind, BusAccessor, BusError};
use mimop::lenient_mmio::{LenientBus, LenientMmio, MmioPolicy};
use mimop::profile::ProfileCounters;
use mimop::rtt_poller::RttMemory;
use mimop::time::Tick;
use mimop_rp_common::DreqSource;
use mimop_rp_common::adc::{Adc, AdcLayout};
use mimop_rp_common::bus::{MemoryMap, SimpleBus};
use mimop_rp_common::dma::{DmaControllerN, DmaTransfer};
use mimop_rp_common::dw_apb_i2c::{I2c, IC_DATA_CMD};
use mimop_rp_common::elf::{ElfError, ElfLoadResult};

use crate::silicon_map::io_address;
use mimop_rp_common::gpio::GpioState;
use mimop_rp_common::io_bank::{
    FUNCSEL_PIO0, FUNCSEL_PIO1, FUNCSEL_PIO2, FUNCSEL_PWM, FUNCSEL_SIO, IoBank0,
};
use mimop_rp_common::lenient_mmio::RpPolicy;
#[cfg(test)]
use mimop_rp_common::pio::RP2350_PIO_MAP;
use mimop_rp_common::pio::block::PioBlockV1 as PioBlock;
use mimop_rp_common::pl022::Spi;
use mimop_rp_common::pwm::{Pwm, PwmLayout};
use mimop_rp_common::uart::rx_enqueue_to_accept as uart_enqueue_to_accept;
use mimop_rp_common::write_kind::{WriteKind, io_data};

use crate::bootrom;
use crate::cpu::coproc::CoprocPorts;
use crate::cpu::decode_cache::{DecodeCache, InsnFlags};
use crate::cpu::execute::{
    FusedOutcome, FusedState, execute_one_cached, execute_one_cached_classified,
};
use crate::cpu::fetch_window::{
    CachedFetchWindow, DirectFetch, FetchPolicy, FetchWindow, Memory, WindowFetch,
};
use crate::cpu::rcp::{Rcp, RcpPort};
use crate::cpu::v7m::block::{
    Block, BlockCache, BlockRun, BlockStop, MAX_BLOCK_BYTES, MAX_BLOCK_INSNS, execute_block,
    execute_lowered_chain, execute_passes,
};
use crate::cpu::{CpuState, Rp2350M33};
use crate::exclusive::{ExclusiveWrite, GlobalMonitor, Master};
use crate::hstx::{
    DREQ_HSTX, FUNCSEL_HSTX, HSTX_CTRL_BASE, HSTX_FIFO_BASE, HSTX_FIRST_GPIO, HSTX_PIN_COUNT, Hstx,
};
use crate::image_def;
use crate::leniency::Leniency;
use crate::mpu::{Mpu, MpuCheckedBus, MpuPolicy, Restriction};
use crate::multicore::{BootAction, Core1BootProtocol};
use crate::nvic::Nvic;
use crate::scs::Scs;
use crate::sio::{SIO_IRQ_FIFO, Sio, SioWriteEffect};
use crate::sysctrl::{self, SysCtrl};
use crate::sysexc::{Lockup, security::SecureCore};
use crate::timer::{TIMER_SIZE, TIMER0_BASE, TIMER1_BASE, Timer};
use crate::uart::{UART0_BASE, UART1_BASE, Uart};
use frame_bus::FrameBus;

#[path = "system/apb.rs"]
mod apb;
pub mod debug;
mod direct_rom;
mod dma_master;
mod power;
#[path = "system/reset.rs"]
mod reset;
mod usb;
mod usb_boot;

type QuietExit = (Result<(), crate::cpu::execute::CpuError>, u32, u8);

/// Negative cache for polling fast-forward attempts (performance only).
#[derive(Default, Clone, Copy)]
struct PollFfBackoff {
    pc: u32,
    skip: u32,
    backoff: u32,
}

struct QuietExpected {
    mode: crate::cpu::ExecMode,
    privileged: bool,
    negative: bool,
    irq_mask: crate::nvic::IrqMask,
    identity: Option<(usize, *const Nvic, *const Scs, *const Mpu)>,
}

/// Select the core through `Ctx`; leave exits to the shared tail.
#[inline(always)]
fn quiet_step<'a, 'm, Ctx, L, P>(
    state: &mut crate::cpu::CpuState,
    cpu_bus: &mut MpuCheckedBus<'m, QuietBus<'a, L>, P>,
    ctx: &Ctx,
    ports: &mut CoprocPorts<'_>,
    decode_cache: &mut DecodeCache,
    window: &mut crate::cpu::fetch_window::CachedFetchWindow,
    fused: &mut crate::cpu::execute::FusedState,
    profile: &mut ProfileCounters,
    expected: &QuietExpected,
) -> Option<QuietExit>
where
    L: CoreBusStorage<'a, Ctx>,
    P: crate::mpu::MpuPolicyStorage<'m, Ctx>,
{
    use crate::cpu::decode_cache::InsnFlags;
    debug_assert_eq!(state.mode(), expected.mode);
    let (pc_before, it_before) = (state.pc(), state.it_state);
    let result = crate::cpu::execute::execute_one_cached_classified::<true, _, _, _>(
        state,
        cpu_bus,
        ctx,
        ports,
        decode_cache,
        window,
        fused,
    );
    // Decode-time flags select the checks. Only MAY_WRITE_PC instructions can
    // leave an EXC_RETURN PC. Quiet-class bodies make no bus access besides
    // `read_sysreg32` (pinned by the encoding-sweep unit test), and a checked
    // fetch outside the window (e.g. executable MMIO) returns MEM, so the
    // MMIO / MPU-register test is needed only for MEM instructions.
    if result.intersects(FusedOutcome::EXIT_MASK) {
        let must_exit = if result.is_fault() {
            true
        } else {
            let flags = result.flags();
            flags.has(InsnFlags::EXIT)
                || (flags.has(InsnFlags::MAY_WRITE_PC) && state.pc() >= 0xF000_0000)
                || (flags.has(InsnFlags::MEM)
                    && (cpu_bus.inner_mut().effects.mmio_accessed || cpu_bus.regs_written_for(ctx)))
        };
        if must_exit {
            return Some((fused.finish(result), pc_before, it_before));
        }
    }
    debug_assert_quiet(state, cpu_bus, ctx, expected);
    profile.inc_cpu_steps();
    None
}

#[inline(always)]
fn debug_assert_quiet<'a, 'm, Ctx, L, P>(
    state: &CpuState,
    cpu_bus: &mut MpuCheckedBus<'m, QuietBus<'a, L>, P>,
    ctx: &Ctx,
    expected: &QuietExpected,
) where
    L: CoreBusStorage<'a, Ctx>,
    P: crate::mpu::MpuPolicyStorage<'m, Ctx>,
{
    debug_assert_eq!(state.mode(), expected.mode);
    debug_assert!(!cpu_bus.inner_mut().effects.mmio_accessed);
    debug_assert!(cpu_bus.inner_mut().effects.deferred.is_none());
    debug_assert!(!cpu_bus.inner_mut().effects.fifo_drained);
    debug_assert!(!cpu_bus.regs_written_for(ctx));
    debug_assert!(!state.sev_requested && !state.wfe_requested && !state.wfi_requested);
    debug_assert_eq!(
        crate::cpu::coproc::is_privileged(state),
        expected.privileged
    );
    debug_assert_eq!(
        mpu_negative_priority(
            cpu_bus.mpu_for(ctx),
            state,
            cpu_bus.inner().local.core(ctx).scs
        ),
        expected.negative
    );
    debug_assert_eq!(crate::sysexc::icsr_mask_of(state), expected.irq_mask);

    if let Some((core, nvic, scs, mpu)) = expected.identity {
        debug_assert_eq!(cpu_bus.inner().local.core(ctx).irq_mask, expected.irq_mask);
        debug_assert_eq!(cpu_bus.core_id(ctx), Some(core));
        cpu_bus.debug_assert_policy_for(ctx, expected.privileged, expected.negative);
        debug_assert_eq!(cpu_bus.inner().local.core(ctx).core_id, core as u32);
        debug_assert_eq!(cpu_bus.inner().local.core(ctx).nvic as *const Nvic, nvic);
        debug_assert_eq!(cpu_bus.inner().local.core(ctx).scs as *const Scs, scs);
        debug_assert_eq!(cpu_bus.mpu_for(ctx) as *const Mpu, mpu);
    }
}

/// Shorter spans cannot amortize validation and the reserved deadline tail.
const MIN_CHAIN_BUDGET: u64 = 4;
/// Instructions that pay for one block validation (DESIGN.md §12.1).
/// Count the whole chain, even when an empty successor ends it. Several
/// short calls can pay for a retry together, unlike a polling prefix.
const MIN_CHAIN_RETIRED: u64 = 8;
/// A PIO pull and the DMA refill can occupy consecutive short slots.
const SLOT_RETRIES: u8 = 2;
/// Limit speculative work while looking past a short prologue.
const CHAIN_HOPS: usize = 4;
/// Initial spacing between attempts outside a productive chain.
const CHAIN_CHUNK: u64 = 17;
/// Cap exponential backoff so repeated misses cannot starve later chains.
const CHAIN_MAX_CHUNK: u64 = 4351;

/// When to try a chain of validated blocks. Persisted across quiet windows so the
/// attempt cost follows executed ticks rather than window entries, and kept
/// behind a reference so the per-tick loop's registers are untouched
/// (DESIGN.md §10.13, §12.1). Results never depend on it.
#[derive(Clone, Copy)]
struct ChainProbe {
    countdown: u64,
    stride: u64,
    hops: usize,
    slot_retries: u8,
}

impl ChainProbe {
    const INITIAL: Self = Self {
        countdown: 0,
        stride: CHAIN_CHUNK,
        hops: 0,
        slot_retries: 0,
    };

    fn back_off(&mut self) -> u64 {
        self.slot_retries = 0;
        self.hops = 0;
        self.stride = (self.stride * 2 + 1).min(CHAIN_MAX_CHUNK);
        self.stride
    }

    fn short_chunk(&mut self, budget: u64) -> u64 {
        // Short DMA windows must not trigger a probe on every tick.
        if self.slot_retries != 0 {
            self.slot_retries -= 1;
            budget
        } else {
            self.stride
        }
    }

    #[inline(never)]
    fn run_chunk<'a, 'm, const DMA: bool, L, P>(
        &mut self,
        cache: &mut BlockCache<Rp2350M33>,
        window: &mut CachedFetchWindow,
        state: &mut CpuState,
        cpu_bus: &mut MpuCheckedBus<'m, QuietBus<'a, L>, P>,
        ports: &mut CoprocPorts<'_>,
        fused: &mut FusedState,
        expected: &QuietExpected,
        profile: &mut ProfileCounters,
        block_ticks: &mut u64,
        irq_probes: u64,
        budget: u64,
        lag: Option<(std::ops::Range<u32>, u64)>,
    ) -> (u64, Result<u64, QuietExit>)
    where
        L: CoreBusStorage<'a, ()>,
        P: crate::mpu::MpuPolicyStorage<'m, ()>,
    {
        debug_assert!(budget > MIN_CHAIN_BUDGET);
        if state.it_state != 0 || cpu_bus.inner().effects.gpio_dirty {
            return (0, Ok(self.stride));
        }
        let validated = cache.fresh_validations();
        // Reserve the deadline tick for PIO/DMA or window end.
        let run = 'chain: {
            let ticks = if DMA && let Some((writes, before_slot)) = lag {
                let run = run_block_chain(
                    cache,
                    window,
                    state,
                    cpu_bus,
                    ports,
                    fused,
                    budget - 1,
                    expected,
                    |block| {
                        let code = block.code_range();
                        !block.mixed() && (code.end <= writes.start || writes.end <= code.start)
                    },
                    (),
                );
                // A paced channel can leave room for ordinary mixed blocks before its next slot.
                if run.retired != 0 || !matches!(run.stop, BlockStop::Declined) {
                    break 'chain run;
                }
                if before_slot <= MIN_CHAIN_BUDGET {
                    let chunk = if cache.refusal_pending() {
                        self.refusal_chunk(cache, cpu_bus.inner().tick.0, *block_ticks)
                    } else {
                        self.short_chunk(before_slot)
                    };
                    return (0, Ok(chunk));
                }
                before_slot
            } else {
                budget
            };
            let bus = cpu_bus.inner();
            let peer = bus.monitor.reservation(1 - bus.local.core(&()).core_id);
            if let Some(peer) = peer {
                run_block_chain(
                    cache,
                    window,
                    state,
                    cpu_bus,
                    ports,
                    fused,
                    ticks - 1,
                    expected,
                    admit_all,
                    peer,
                )
            } else {
                run_block_chain(
                    cache,
                    window,
                    state,
                    cpu_bus,
                    ports,
                    fused,
                    ticks - 1,
                    expected,
                    admit_all,
                    (),
                )
            }
        };
        let BlockRun { retired, stop } = run;
        profile.add_total_steps(retired);
        profile.add_cpu_steps(retired);
        profile.add_timer_settles(retired);
        profile.add_irq_checks(retired * irq_probes);
        *block_ticks += retired;
        let exit = match stop {
            BlockStop::Fault(outcome) => Some((fused.finish(outcome), state.pc(), 0)),
            BlockStop::Exit { pc_before } => Some((Ok(()), pc_before, 0)),
            _ => None,
        };
        if let Some(exit) = exit {
            profile.inc_total_steps();
            // A fault or exit may leave a refusal for the next attempt to settle.
            return (retired, Err(exit));
        }
        let chunk = if cache.refusal_pending() {
            self.refusal_chunk(
                cache,
                cpu_bus.inner().tick.0.saturating_add(retired),
                *block_ticks,
            )
        } else if retired >= MIN_CHAIN_RETIRED * (1 + cache.fresh_validations() - validated) {
            self.slot_retries = SLOT_RETRIES;
            self.hops = 0;
            self.stride = CHAIN_CHUNK;
            // Leave one ordinary tick for the deadline or the instruction that stopped us.
            1
        } else if retired == 0 && matches!(stop, BlockStop::Declined) {
            // Polling loops can decline on every entry.
            self.back_off()
        } else if self.hops < CHAIN_HOPS && self.stride == CHAIN_CHUNK {
            // Space out retries across short stretches of rejected instructions.
            self.slot_retries = if matches!(stop, BlockStop::Budget) {
                SLOT_RETRIES
            } else {
                0
            };
            // An overlapping store invalidates the code that informed earlier
            // misses. Start a fresh hop round against the new bytes.
            if matches!(stop, BlockStop::CodeWritten) {
                self.hops = 0;
            }
            let hop = 1 << self.hops;
            self.hops += 1;
            hop
        } else {
            self.back_off()
        };
        (retired, Ok(chunk))
    }

    #[cold]
    fn refusal_chunk(
        &mut self,
        cache: &mut BlockCache<Rp2350M33>,
        now: u64,
        block_ticks: u64,
    ) -> u64 {
        self.stride = CHAIN_CHUNK;
        self.hops = 0;
        // A shifted probe would build a second series of straight-line blocks.
        let wait = cache.settle_refusal(now, block_ticks, 0);
        wait.max(1)
            .checked_next_multiple_of(MAX_BLOCK_INSNS as u64)
            .unwrap_or(u64::MAX)
    }
}

// Isolate long self-loops from register pressure in the chain and keep
// frequent transitions between other blocks inline (DESIGN §10.13).
#[inline(never)]
fn run_linear_alu_loop<B: BusAccessor<()>>(
    state: &mut CpuState,
    bus: &mut B,
    ports: &mut CoprocPorts<'_>,
    block: &Block,
    start: usize,
    budget: u64,
    fused: &mut FusedState,
) -> BlockRun {
    execute_passes::<false, true, _, _, _>(state, bus, &(), ports, block, start, budget, fused)
}

// Keep the store guard local to the executor. Declines and code writes
// stop the chain, so neither flag survives a block boundary.
#[inline(never)]
fn run_complex_loop<'a, 'm, L, P>(
    state: &mut CpuState,
    cpu_bus: &mut MpuCheckedBus<'m, QuietBus<'a, L>, P>,
    code: std::ops::Range<u32>,
    ports: &mut CoprocPorts<'_>,
    block: &Block,
    start: usize,
    budget: u64,
    fused: &mut FusedState,
    mode: impl block_bus::Mode,
) -> BlockRun
where
    L: CoreBusStorage<'a, ()>,
    P: crate::mpu::MpuPolicyStorage<'m, ()>,
{
    if block.mixed() {
        let mut bus = block_bus::BlockBus::new(cpu_bus, code, mode);
        execute_block::<true, _, _, _>(state, &mut bus, &(), ports, block, start, budget, fused)
    } else {
        execute_passes::<false, false, _, _, _>(
            state,
            cpu_bus,
            &(),
            ports,
            block,
            start,
            budget,
            fused,
        )
    }
}

/// Negative entries depend on live code just as loop heads do.
#[inline(never)]
fn validated_block<'a, B>(
    cache: &'a mut BlockCache<Rp2350M33>,
    window: &mut CachedFetchWindow,
    bus: &B,
    pc: u32,
) -> Option<&'a Block>
where
    CachedFetchWindow: FetchPolicy<(), B>,
{
    let live = window.code_bytes(bus, &(), pc, MAX_BLOCK_BYTES as u32)?;
    cache.validated(pc, live)
}

// Keep unrestricted admission independent of the caller's core and DMA parameters.
fn admit_all(_: &Block) -> bool {
    true
}

// Only a validated loop head can confirm a suffix PC is an instruction boundary.
#[inline(never)]
fn run_block_chain<'a, 'm, L, P>(
    cache: &mut BlockCache<Rp2350M33>,
    window: &mut CachedFetchWindow,
    state: &mut CpuState,
    cpu_bus: &mut MpuCheckedBus<'m, QuietBus<'a, L>, P>,
    ports: &mut CoprocPorts<'_>,
    fused: &mut FusedState,
    budget: u64,
    expected: &QuietExpected,
    admit: impl Fn(&Block) -> bool,
    mode: impl block_bus::Mode,
) -> BlockRun
where
    L: CoreBusStorage<'a, ()>,
    P: crate::mpu::MpuPolicyStorage<'m, ()>,
{
    let probe = state.pc();
    let Some(block) = validated_block(cache, window, &*cpu_bus, probe).filter(|b| b.runnable())
    else {
        return BlockRun {
            retired: 0,
            stop: BlockStop::Ended,
        };
    };
    // begin_chain_with_entry stamps both the probe and any redirected
    // head. Every stamp must prove admission even for implicit successors.
    if !admit(block) {
        return BlockRun {
            retired: 0,
            stop: BlockStop::Declined,
        };
    }
    let (block, start, suffix_end) = if block.self_loop() {
        (block, 0, 0)
    } else {
        // The suffix can validate bytes beyond the head's checked range.
        // Both validations are reused after a successful redirect.
        let suffix = block.code_range();
        if let Some(head) = block.loop_head_hint()
            && let Some(candidate) = validated_block(cache, window, &*cpu_bus, head)
            && candidate.self_loop()
            && let Some(start) = candidate.entry_index(probe)
        {
            if !admit(candidate) {
                return BlockRun {
                    retired: 0,
                    stop: BlockStop::Declined,
                };
            }
            (candidate, start, suffix.end)
        } else {
            return run_chain_body(
                cache, window, state, cpu_bus, ports, fused, budget, expected, suffix, probe, 0,
                admit, mode,
            );
        }
    };

    // Even a pure ALU loop must protect its instruction fetches from the peer.
    let hull = || {
        let code = block.code_range();
        code.start..code.end.max(suffix_end)
    };
    mode.hull(hull());
    let (run, code) = if !block.mixed() && block.linear() {
        let run = run_linear_alu_loop(state, cpu_bus, ports, block, start, budget, fused);
        (run, None)
    } else {
        let code = hull();
        let run = run_complex_loop(
            state,
            cpu_bus,
            code.clone(),
            ports,
            block,
            start,
            budget,
            fused,
            mode,
        );
        (run, Some(code))
    };
    debug_assert!(
        matches!(run.stop, BlockStop::CodeWritten)
            || window
                .code_bytes(&*cpu_bus, &(), hull().start, block.validation_len())
                .is_some_and(|live| block.matches(live))
    );
    debug_assert_quiet(state, cpu_bus, &(), expected);
    if !matches!(run.stop, BlockStop::Ended) {
        return run;
    }
    debug_assert_eq!(state.it_state, 0);
    if state.it_state != 0 {
        return run;
    }
    let hull = code.unwrap_or_else(hull);
    run_chain_body(
        cache,
        window,
        state,
        cpu_bus,
        ports,
        fused,
        budget,
        expected,
        hull,
        probe,
        run.retired,
        admit,
        mode,
    )
}

#[inline(never)]
fn run_chain_body<'a, 'm, L, P>(
    cache: &mut BlockCache<Rp2350M33>,
    window: &mut CachedFetchWindow,
    state: &mut CpuState,
    cpu_bus: &mut MpuCheckedBus<'m, QuietBus<'a, L>, P>,
    ports: &mut CoprocPorts<'_>,
    fused: &mut FusedState,
    budget: u64,
    expected: &QuietExpected,
    hull: std::ops::Range<u32>,
    probe: u32,
    mut retired: u64,
    admit: impl Fn(&Block) -> bool,
    mode: impl block_bus::Mode,
) -> BlockRun
where
    L: CoreBusStorage<'a, ()>,
    P: crate::mpu::MpuPolicyStorage<'m, ()>,
{
    use block_bus::BlockBus;
    enum ChainBus<'b, B, M> {
        Plain(&'b mut B, std::ops::Range<u32>),
        Mixed(BlockBus<'b, B, M>),
    }
    // The hull starts at the probe unless a validated loop head preceded it.
    mode.hull(hull.clone());
    cache.begin_chain_with_entry(probe, hull.start);
    let mut pc = state.pc();
    let mut bus = ChainBus::Plain(cpu_bus, hull);
    let stop = loop {
        let (inner, hull) = match &mut bus {
            ChainBus::Plain(inner, code) => (&mut **inner, code),
            ChainBus::Mixed(bus) => (&mut *bus.inner, &mut bus.code),
        };
        let Some((slot, reused)) = cache.chain_block_if(
            pc,
            || window.code_bytes(&*inner, &(), pc, MAX_BLOCK_BYTES as u32),
            &admit,
        ) else {
            break BlockStop::Ended;
        };
        // The lowered executor also reads stamped successors, so the block
        // must borrow the cache shared.
        let block = cache.at(slot);
        if reused {
            debug_assert!(
                window
                    .code_bytes(&*inner, &(), pc, MAX_BLOCK_BYTES as u32)
                    .is_some_and(|live| block.matches(live))
            );
        } else {
            let range = block.code_range();
            hull.start = hull.start.min(range.start);
            hull.end = hull.end.max(range.end);
            mode.hull(hull.clone());
        }

        let remaining = budget - retired;
        let (run, inner) = if block.self_loop() && !block.lowered() {
            let run = if !block.mixed() && block.linear() {
                run_linear_alu_loop(state, inner, ports, block, 0, remaining, fused)
            } else {
                run_complex_loop(
                    state,
                    inner,
                    hull.clone(),
                    ports,
                    block,
                    0,
                    remaining,
                    fused,
                    mode,
                )
            };
            (run, inner)
        } else if block.lowered() || block.mixed() {
            if let ChainBus::Plain(inner, code) = bus {
                bus = ChainBus::Mixed(BlockBus::new(inner, code, mode));
            }
            let ChainBus::Mixed(bus) = &mut bus else {
                unreachable!()
            };
            let run = if block.lowered() {
                execute_lowered_chain(state, bus, &(), ports, cache, block, 0, remaining, fused)
            } else {
                execute_block::<true, _, _, _>(state, bus, &(), ports, block, 0, remaining, fused)
            };
            (run, &mut *bus.inner)
        } else {
            let run = execute_block::<false, _, _, _>(
                state,
                inner,
                &(),
                ports,
                block,
                0,
                remaining,
                fused,
            );
            (run, inner)
        };
        debug_assert!(
            matches!(run.stop, BlockStop::CodeWritten)
                || window
                    .code_bytes(&*inner, &(), pc, block.validation_len())
                    .is_some_and(|live| block.matches(live))
        );
        debug_assert_quiet(state, inner, &(), expected);
        retired += run.retired;
        if !matches!(run.stop, BlockStop::Ended) {
            break run.stop;
        }
        pc = state.pc();
        // Only complete IT groups can reach a block boundary.
        debug_assert_eq!(state.it_state, 0);
        if state.it_state != 0 {
            break BlockStop::Ended;
        }
    };
    BlockRun { retired, stop }
}

/// Runs clk_adc from the ring oscillator.
#[cfg(test)]
fn start_clk_adc(sys: &mut Rp2350System) {
    let clocks = &mut sys.periph.sysctrl.clocks;
    clocks.write(0x6c, 1 << 11 | 2 << 5, WriteKind::Normal, 0);
}

#[derive(Default)]
struct DmaStepOutcome {
    transferred: bool,
    escape: bool,
}

/// The slave never answers (§2.1.4). The core takes the bus fault now and runs its
/// handler once the bridge gives up. DMA waits before it retires the transfer.
fn stalls_apb(
    periph: &mut Peripherals,
    effects: &mut BusEffects,
    core: u32,
    address: u32,
    now: u64,
) -> bool {
    if !periph.sysctrl.crossing_stopped(address, now) {
        return false;
    }
    if effects.dma_master.is_none() {
        periph.sysctrl.clocks.stall_apb(now);
        periph.sysctrl.clocks.wait_apb(core as usize);
        effects.mmio_accessed = true;
    }
    true
}

fn dreq_asserted(periph: &Peripherals, treq: u8) -> bool {
    let fifo = |pio: &PioBlock, base: u8| {
        let offset = treq - base;
        if offset < 4 {
            !pio.fifo[offset as usize].tx_full()
        } else {
            !pio.fifo[(offset - 4) as usize].rx_empty()
        }
    };
    match treq {
        0..=7 => fifo(&periph.pio0, 0),
        8..=15 => fifo(&periph.pio1, 8),
        16..=23 => fifo(&periph.pio2, 16),
        DREQ_SPI0_TX => periph.apb_active && periph.spi0.tx_dreq(),
        DREQ_SPI0_RX => periph.apb_active && periph.spi0.rx_dreq(),
        DREQ_SPI1_TX => periph.apb_active && periph.spi1.tx_dreq(),
        DREQ_SPI1_RX => periph.apb_active && periph.spi1.rx_dreq(),
        DREQ_I2C0_TX => periph.apb_active && periph.i2c0.tx_request(),
        DREQ_I2C0_RX => periph.apb_active && periph.i2c0.rx_request(),
        DREQ_I2C1_TX => periph.apb_active && periph.i2c1.tx_request(),
        DREQ_I2C1_RX => periph.apb_active && periph.i2c1.rx_request(),
        DREQ_UART0_TX => periph.uart0.tx_dma_enabled() && periph.uart0.tx_space_available(),
        DREQ_UART0_RX => periph.uart0.rx_dma_enabled() && periph.uart0.rx_available(),
        DREQ_UART1_TX => periph.uart1.tx_dma_enabled() && periph.uart1.tx_space_available(),
        DREQ_UART1_RX => periph.uart1.rx_dma_enabled() && periph.uart1.rx_available(),
        DREQ_HSTX => periph.hstx.dreq(),
        DREQ_ADC => periph.apb_active && periph.adc.dreq_asserted(),
        49 => periph
            .qmi
            .as_ref()
            .is_some_and(crate::qmi::Qmi::stream_ready),
        53 => periph.sysctrl.rom.trace.dreq(),
        54 => periph.sysctrl.rom.sha.dreq(),
        DREQ_XIP_QMITX => periph
            .qmi
            .as_ref()
            .is_some_and(crate::qmi::Qmi::direct_tx_ready),
        DREQ_XIP_QMIRX => periph
            .qmi
            .as_ref()
            .is_some_and(crate::qmi::Qmi::direct_rx_available),
        _ => false,
    }
}

fn dma_access_stays_local(periph: &Peripherals, address: u32, is_write: bool) -> bool {
    match decode_mmio(address) {
        MmioRegion::Pio { index, offset, .. } => {
            let pio = match index {
                0 => &periph.pio0,
                1 => &periph.pio1,
                _ => &periph.pio2,
            };
            let word = offset & !3;
            (if is_write {
                (PIO_TXF0..=PIO_TXF3).contains(&word)
            } else {
                (PIO_RXF0..=PIO_RXF3).contains(&word)
            }) && pio.cpu_access_stays_local(word, is_write)
        }
        _ => false,
    }
}

// The inline caller has already proved that each endpoint is memory or a
// directionally valid PIO FIFO access.
#[inline]
fn dma_local_read<const WIDTH: u32>(
    bus: &mut SimpleBus,
    periph: &mut Peripherals,
    address: u32,
) -> Option<u32> {
    let memory = match WIDTH {
        1 => bus.read8(&(), address).map(u32::from),
        2 => bus.read16(&(), address).map(u32::from),
        _ => bus.read32(&(), address),
    };
    if let Ok(value) = memory {
        return Some(value);
    }
    debug_assert!(dma_access_stays_local(periph, address, false));
    let MmioRegion::Pio { index, offset, .. } = decode_mmio(address & !3) else {
        return None;
    };
    if !(PIO_RXF0..=PIO_RXF3).contains(&offset)
        || !offset.is_multiple_of(4)
        || WIDTH == 4 && !address.is_multiple_of(4)
    {
        return None;
    }
    let pio = match index {
        0 => &mut periph.pio0,
        1 => &mut periph.pio1,
        _ => &mut periph.pio2,
    };
    let word = pio.read_reg_mut(offset);
    Some(match WIDTH {
        1 => (word >> ((address & 3) * 8)) & 0xff,
        2 => (word >> (((address >> 1) & 1) * 16)) & 0xffff,
        _ => word,
    })
}

#[inline]
fn dma_local_write<const WIDTH: u32>(
    bus: &mut SimpleBus,
    periph: &mut Peripherals,
    address: u32,
    value: u32,
    tick: Tick,
) -> bool {
    let memory = match WIDTH {
        1 => bus.write8(&(), address, value as u8),
        2 => bus.write16(&(), address, value as u16),
        _ => bus.write32(&(), address, value),
    };
    if memory.is_ok() {
        return true;
    }
    debug_assert!(dma_access_stays_local(periph, address, true));
    let MmioRegion::Pio {
        index,
        offset,
        write_kind,
    } = decode_mmio(address)
    else {
        return false;
    };
    if !(PIO_TXF0..PIO_TXF3 + 4).contains(&offset) || WIDTH == 4 && !offset.is_multiple_of(4) {
        return false;
    }
    let pio = match index {
        0 => &mut periph.pio0,
        1 => &mut periph.pio1,
        _ => &mut periph.pio2,
    };
    pio.write_reg(
        offset & !3,
        io_data(address, value, WIDTH),
        write_kind,
        tick,
    );
    true
}

fn dma_transfer_stays_local(
    bus: &SimpleBus,
    periph: &Peripherals,
    dma: &DmaControllerN<16>,
    channel: usize,
    transfer: &DmaTransfer,
) -> bool {
    dma_endpoints_stay_local(bus, periph, transfer) && !dma.completion_escapes_inline(channel)
}

#[inline]
fn dma_endpoints_stay_local(bus: &SimpleBus, periph: &Peripherals, transfer: &DmaTransfer) -> bool {
    let size = transfer.data_size;
    let read = transfer.read_addr;
    let write = transfer.write_addr;
    let in_sram = |addr: u32| addr.wrapping_sub(0x2000_0000) <= 520 * 1024 - size;
    if (read | write) & (size - 1) == 0 && in_sram(read) && in_sram(write) {
        return true;
    }
    let memory = |address: u32, width: u32, is_write| {
        (address & (width - 1) == 0 && address.wrapping_sub(0x2000_0000) <= 520 * 1024 - width)
            || bus.is_memory_access(address, width, is_write)
    };
    let access = |address, width, is_write| {
        memory(address, width, is_write) || dma_access_stays_local(periph, address, is_write)
    };
    (size < 4 || (read | write).is_multiple_of(4))
        && access(read, size, false)
        && access(write, size, true)
}

/// Each channel can issue at most once per tick. Arbitration and DREQ stalls
/// can only shorten the prefix that actually runs. No completion in this
/// prefix may change the set of possible writers or signal the CPU.
fn dma_horizon<L>(
    inner: &QuietBus<'_, L>,
    mut ticks: u64,
    blocked_write: &mut Option<(usize, u32)>,
) -> (u64, std::ops::Range<u32>) {
    let mut writes = std::ops::Range {
        start: u32::MAX,
        end: 0,
    };
    if inner.dma.has_pending_settle() {
        return (0, writes);
    }
    for (channel, t, remaining, escapes) in inner.dma.busy_transfers() {
        if escapes {
            ticks = ticks.min(u64::from(remaining.saturating_sub(1)));
        }
        let size = t.data_size;
        // Fixed endpoints retain the ordinary slot's FIFO and narrow-write
        // rules. Only MMIO could change PIO IRQ enables during this window.
        if !dma_endpoints_stay_local(inner.bus, inner.periph, &t) {
            // A fixed APB destination rules out lag regardless of DREQ,
            // source progress or other channels. PIO locality can change.
            if !t.incr_write && (0x4000_0000..0x5000_0000).contains(&t.write_addr) {
                *blocked_write = Some((channel, t.write_addr));
            }
            return (0, writes);
        }
        for (addr, incr) in [(t.read_addr, t.incr_read), (t.write_addr, t.incr_write)] {
            if incr {
                let offset = addr.wrapping_sub(RP2350_MEMORY_MAP.sram_base);
                let units = (RP2350_MEMORY_MAP.sram_size as u32).saturating_sub(offset) / size;
                if !addr.is_multiple_of(size) {
                    return (0, writes);
                }
                if units < remaining {
                    ticks = ticks.min(u64::from(units));
                }
            }
        }
        // A later channel may shrink the horizon. Keeping the larger hull
        // only rejects extra blocks.
        let count = if t.incr_write {
            ticks.min(u64::from(remaining)) as u32
        } else {
            1
        };
        let Some(end) = t.write_addr.checked_add(count * size) else {
            return (0, writes);
        };
        // Taking a reservation signals an event, which only settle_tick can
        // deliver, and catch-up cannot escape to it. Blocks cannot reserve,
        // so the answer holds for the whole chain. Tested per channel: the
        // hull of an SRAM and a PIO destination covers almost everything.
        if inner.monitor.dma_would_clear(t.write_addr, count * size) {
            return (0, writes);
        }
        writes.start = writes.start.min(t.write_addr);
        writes.end = writes.end.max(end);
    }
    (ticks, writes)
}

/// Advance the DMA engine by one transfer unit at `tick` (the incremented
/// reference tick), over explicit borrows so the fused loops can call it.
///
/// Inline slots must escape before even a FIFO read if the write could
/// signal a reservation loss. Only full settle can deliver that event.
fn step_dma_with(
    bus: &mut SimpleBus,
    periph: &mut Peripherals,
    dma: &mut DmaControllerN<16>,
    monitor: &mut GlobalMonitor,
    tick: Tick,
) -> DmaStepOutcome {
    if dma.has_pending_settle() {
        return DmaStepOutcome {
            escape: true,
            ..DmaStepOutcome::default()
        };
    }
    let Some((channel, transfer)) = dma.peek_inline(|treq| dreq_asserted(periph, treq)) else {
        dma.settle();
        return DmaStepOutcome::default();
    };
    if !dma_transfer_stays_local(bus, periph, dma, channel, &transfer)
        || monitor.dma_would_clear(transfer.write_addr, transfer.data_size)
    {
        return DmaStepOutcome {
            escape: true,
            ..DmaStepOutcome::default()
        };
    }
    let written = match transfer.data_size {
        1 => {
            let data = dma_local_read::<1>(bus, periph, transfer.read_addr)
                .expect("validated local DMA read");
            dma_local_write::<1>(bus, periph, transfer.write_addr, data, tick)
        }
        2 => {
            let data = dma_local_read::<2>(bus, periph, transfer.read_addr)
                .expect("validated local DMA read");
            dma_local_write::<2>(bus, periph, transfer.write_addr, data, tick)
        }
        _ => {
            let data = dma_local_read::<4>(bus, periph, transfer.read_addr)
                .expect("validated local DMA read");
            dma_local_write::<4>(bus, periph, transfer.write_addr, data, tick)
        }
    };
    assert!(written, "validated local DMA write");

    dma.commit_inline(channel);
    dma.settle();

    DmaStepOutcome {
        transferred: true,
        escape: false,
    }
}

#[inline(never)]
fn step_quiet_dma_slot<L>(inner: &mut QuietBus<'_, L>, tick: Tick) -> (u64, bool) {
    let outcome = step_dma_with(inner.bus, inner.periph, inner.dma, inner.monitor, tick);
    // An inline slot never leaves settle work behind (pending work escapes
    // before the slot runs), so an idle outcome means nothing is ready.
    debug_assert!(outcome.escape || !inner.dma.has_pending_settle());
    let next = if outcome.transferred {
        tick.0 + 1
    } else {
        u64::MAX
    };
    (next, outcome.escape)
}

/// Settle the quiet peripherals after advancing a complete tick.
#[inline(always)]
fn quiet_tick_tail<const INLINE_DMA: bool, const PWM: bool, L>(
    inner: &mut QuietBus<'_, L>,
    tick: Tick,
    inline_pio: bool,
    resolved_gpio: &mut GpioState,
    resolved_gpio_hi: &mut GpioState,
    profile: &mut ProfileCounters,
    next_pio: &mut u64,
    quiet_gpio: &mut Option<QuietGpioResolve>,
    batch_dma_next: &mut u64,
) -> bool {
    // DMA rides on the inline-PIO instantiation: `cpu_only_window` sets the
    // inline flag whenever a channel is active, so a loop without it
    // carries no DMA code. `next_pio` is then the earliest of the PIO
    // deadlines and the next DMA slot (`batch_dma_next`).
    let inline_dma = inline_pio && INLINE_DMA;
    #[cfg(debug_assertions)]
    if PWM {
        debug_assert_quiet_pwm(inner.periph, tick.0);
    }
    if inline_pio {
        if inline_dma && *batch_dma_next == u64::MAX {
            // Skipped slot: nothing has asserted a DREQ since the last
            // readiness check (see `cpu_only_window`).
            debug_assert!(
                inner
                    .dma
                    .peek_inline(|treq| dreq_asserted(inner.periph, treq))
                    .is_none()
            );
        }
        if *next_pio == tick.0 {
            if inline_dma && *batch_dma_next == tick.0 {
                let (next, escape) = step_quiet_dma_slot(inner, tick);
                *batch_dma_next = next;
                if escape {
                    return true;
                }
            }
            if !inline_dma || pio_next_due(inner.periph) == tick.0 {
                if inner.effects.gpio_dirty {
                    resolve_gpio_quiet::<PWM>(
                        inner.periph,
                        resolved_gpio,
                        resolved_gpio_hi,
                        profile,
                    );
                    inner.effects.gpio_dirty = false;
                }
                if inner.periph.step_pio(
                    tick,
                    resolved_gpio,
                    resolved_gpio_hi,
                    quiet_gpio.as_ref().unwrap().relocated,
                    inline_dma && *batch_dma_next == u64::MAX,
                ) {
                    *batch_dma_next = tick.0 + 1;
                }
                *next_pio = pio_next_due(inner.periph);
                #[cfg(feature = "profile")]
                profile.lazy_pwm_pio_post_resolve();
                let quiet = quiet_gpio.as_mut().unwrap();
                quiet.settle::<PWM>(
                    inner.periph,
                    #[cfg(debug_assertions)]
                    tick.0,
                    resolved_gpio,
                    resolved_gpio_hi,
                    profile,
                );
                if quiet.strips {
                    inner
                        .periph
                        .sample_strips(tick, resolved_gpio, resolved_gpio_hi);
                }
            } else if inner.effects.gpio_dirty {
                resolve_gpio_quiet::<PWM>(inner.periph, resolved_gpio, resolved_gpio_hi, profile);
                inner.effects.gpio_dirty = false;
            }
            if inline_dma {
                *next_pio = pio_next_due(inner.periph).min(*batch_dma_next);
            }
        } else if inner.effects.gpio_dirty {
            resolve_gpio_quiet::<PWM>(inner.periph, resolved_gpio, resolved_gpio_hi, profile);
            inner.effects.gpio_dirty = false;
        }
    } else if inner.effects.gpio_dirty {
        // A full-word TXF push stays local but the existing bus
        // policy marks every PIO write dirty. Preserve step_one's
        // resolve (including host pub-field pokes) on that tick.
        resolve_gpio_quiet::<PWM>(inner.periph, resolved_gpio, resolved_gpio_hi, profile);
        inner.effects.gpio_dirty = false;
    }
    false
}

/// RP2350 memory-region geometry (datasheet §2.2).
pub const RP2350_MEMORY_MAP: MemoryMap = MemoryMap {
    rom_base: 0x0000_0000,
    rom_size: 32 * 1024, // 32KB boot ROM
    xip_base: 0x1000_0000,
    xip_size: 4 * 1024 * 1024, // 4MB (Pico 2 flash)
    sram_base: 0x2000_0000,
    sram_size: 520 * 1024, // 520KB
};

/// IO_BANK0 base on RP2350 (RP2040: 0x40014000).
const IO_BANK0_BASE: u32 = 0x4002_8000;
/// RP2350 bank0 GPIO count.
const GPIO_COUNT: usize = 48;
/// SIO register block (4KB window at the usual RP base).
const SIO_BASE: u32 = 0xD000_0000;
const GPIO_IN: u32 = 0x004;
const SIO_END: u32 = 0xD000_1000;
/// PL011 register block size.
const UART_SIZE: u32 = 0x1000;
// FUNCSEL_SIO / FUNCSEL_PIO0/1/2 come from `mimop_rp_common::io_bank` so the
// values stay consistent between RP2040 and RP2350.

// ---------------------------------------------------------------------------
// RP2350 system DREQ indices.
//
// These are SoC-local constants — deliberately NOT the `rp-common`
// `DREQ_ADC = 36` (an RP2040 number). A `DmaChannel`'s `TREQ_SEL` field
// selects one of these; `dreq_asserted` checks the matching peripheral source.
//
// Source: RP2350 Datasheet §12.6.4.1 (System DREQ table) — **verify against
// silicon**. The PoC's *correctness* only needs `assemble_dreq` and the
// tests to agree on these values (internal consistency); matching the real
// hardware DREQ numbers (*fidelity*) is what still needs datasheet/silicon
// confirmation.
//
// Plausibility cross-check: RP2040 places the UART DREQs at 20..23. RP2350
// inserts a third PIO block (PIO2) whose 8 DREQs occupy 16..23, shifting the
// downstream peripherals (incl. UART) up by 8 — which lands UART0/1 TX/RX at
// 28..31. So these are reasoned values, not a blind guess; a datasheet
// §12.6.4.1 lookup should *confirm* rather than *discover* them.
/// DREQ index: UART0 TX FIFO has space (drives mem→UART0_DR transfers).
const DREQ_UART0_TX: u8 = 28;
/// DREQ index: UART0 RX FIFO has data (drives UART0_DR→mem transfers).
const DREQ_UART0_RX: u8 = 29;
/// DREQ index: UART1 TX FIFO has space.
const DREQ_UART1_TX: u8 = 30;
/// DREQ index: UART1 RX FIFO has data.
const DREQ_UART1_RX: u8 = 31;

// RP2350 system DREQ assignments (pico-sdk dreq.h).
const DREQ_SPI0_TX: u8 = 24;
const DREQ_SPI0_RX: u8 = 25;
const DREQ_SPI1_TX: u8 = 26;
const DREQ_SPI1_RX: u8 = 27;
const DREQ_I2C0_TX: u8 = 44;
const DREQ_I2C0_RX: u8 = 45;
const DREQ_I2C1_TX: u8 = 46;
const DREQ_I2C1_RX: u8 = 47;
const DREQ_ADC: u8 = 48;
const DREQ_XIP_QMITX: u8 = 50;
const DREQ_XIP_QMIRX: u8 = 51;

// PIO DREQ table. RP2350 wires each PIO block's four
// state-machine TX/RX FIFOs to dedicated DREQ indices. The mapping mirrors
// the RP2040 PIO0/1 layout (0..15) and extends with PIO2 at 16..23.
//
//   PIO0 TX SM0..3 = 0..3      PIO0 RX SM0..3 = 4..7
//   PIO1 TX SM0..3 = 8..11     PIO1 RX SM0..3 = 12..15
//   PIO2 TX SM0..3 = 16..19    PIO2 RX SM0..3 = 20..23
//
// Source: RP2350 Datasheet §12.6.4.1 (System DREQ table) — internal
// consistency between `assemble_dreq` and PIO-paced DMA tests is the PoC
// correctness requirement; matching silicon DREQ numbers (fidelity) is a
// datasheet confirm-pass.
//
// `assemble_dreq` does NOT gate on `sm_enabled`: a common firmware pattern
// is to pre-fill the TX FIFO via DMA *before* enabling the SM, which would
// otherwise stall forever waiting on a DREQ that only asserts after SM
// enable. The DREQ tracks pure FIFO state (TX not full / RX not empty)
// exactly as the silicon does (Datasheet §3.5.4.1).
/// PIO0 TX SM0 (FIFO not full).
#[cfg(test)]
const DREQ_PIO0_TX_SM0: u8 = 0;
/// PIO0 RX SM0 (FIFO not empty).
#[cfg(test)]
const DREQ_PIO0_RX_SM0: u8 = 4;
/// PIO1 TX SM0.
#[cfg(test)]
const DREQ_PIO1_TX_SM0: u8 = 8;
/// PIO1 RX SM0.
#[cfg(test)]
const DREQ_PIO1_RX_SM0: u8 = 12;
/// PIO2 TX SM0.
#[cfg(test)]
const DREQ_PIO2_TX_SM0: u8 = 16;
/// PIO2 RX SM0.
#[cfg(test)]
const DREQ_PIO2_RX_SM0: u8 = 20;

// FIFO offsets eligible for inline DMA.
const PIO_TXF0: u32 = 0x010;
const PIO_TXF3: u32 = 0x01C;
const PIO_RXF0: u32 = 0x020;
const PIO_RXF3: u32 = 0x02C;

/// Per-core architecture selection (OTP ARCHSEL bit0=core0, bit1=core1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Arch {
    Arm,
    RiscV,
}

/// Architecture selection for both cores.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ArchSel {
    pub core0: Arch,
    pub core1: Arch,
}

impl ArchSel {
    /// The value of `ARCHSEL`, §13.9.
    fn bits(self) -> u32 {
        let bit = |arch| u32::from(arch == Arch::RiscV);
        bit(self.core0) | bit(self.core1) << 1
    }

    fn secondary_rcp(self) -> crate::cpu::rcp::RcpCoreState {
        crate::cpu::rcp::RcpCoreState {
            salt_valid: self.core0 == Arch::RiscV && self.core1 == Arch::Arm,
            ..Default::default()
        }
    }
}

impl Default for ArchSel {
    fn default() -> Self {
        Self {
            core0: Arch::Arm,
            core1: Arch::Arm,
        }
    }
}

/// CPU core slot — either ARM Cortex-M33 or RISC-V Hazard3.
///
/// Keep the Arm state inline for the quiet execution loops.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[allow(clippy::large_enum_variant)]
pub enum CpuCore {
    /// ARM Cortex-M33 (ARMv8-M, Thumb-2, NVIC with 52 IRQ / 4-bit priority).
    Arm(crate::cpu::CpuState),
    /// RISC-V Hazard3 (RV32IMAC + Xh3, custom interrupt controller).
    RiscV(Box<mimop_riscv::hazard3::Hart>),
}

/// Peripheral instances reached through the per-instruction bus view.
///
/// Grouped behind a single `&mut` in `SystemBus`
/// because `step_core` rebuilds the bus view for every instruction and
/// each separate `&mut` field costs a store on that hot path (same
/// reasoning as `mimop_rp2040::system::Peripherals`).
///
/// Per-core state
/// (NVIC / SCS / MPU), the exclusive monitor and the RCP also stay in
/// [`Rp2350System`]: they are selected by core id or borrowed by other
/// views (MPU decorator, coprocessor ports).
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Peripherals {
    /// Sticky once firmware writes SPI, I2C, ADC or PWM, or a host injects
    /// I2C data. Reset register values cannot schedule ADC/PWM work or SPI
    /// DREQ/IRQ. I2C's default interrupt mask is nonzero, but IC_ENABLE is
    /// clear; host RX overflow is the exception and must mark activity.
    apb_active: bool,
    #[serde(skip)]
    e3: bool,
    #[serde(skip)]
    e17: bool,
    #[serde(skip)]
    e28: bool,
    // Share the existing IRQ sampler guard with USB. APB activity requires
    // sampling every tick, otherwise sleep until a link event or forced IRQ.
    #[serde(skip)]
    irq_poll: u64,
    #[serde(skip)]
    window_due: u64,
    /// A PWM or SPI register write changed pad levels since the last APB settle.
    /// Kept here rather than in `DmaStepOutcome` so DMA memory transfers do
    /// not carry the hint (a third outcome flag cost ~4 insn per transfer).
    pub(crate) apb_pads_dirty: bool,
    pub spi_bus: mimop_rp_common::spi::SpiBus,
    pub sysctrl: SysCtrl,
    pub sio: Sio,
    pub io_bank0: IoBank0,
    pub uart0: Uart,
    pub uart1: Uart,
    pub(crate) spi0: Spi,
    pub(crate) spi1: Spi,
    pub(crate) i2c0: I2c,
    pub(crate) i2c1: I2c,
    pub i2c_bus: mimop_rp_common::dw_apb_i2c::network::Network,
    pub strips: mimop::components::ws2812::Strips,
    pub(crate) adc: Adc,
    pub(crate) pwm: Pwm,
    pub timer0: Timer,
    pub timer1: Timer,
    /// PIO blocks 0/1/2 (RP2350 has three; RP2040 has two).
    pub pio0: PioBlock,
    pub pio1: PioBlock,
    pub pio2: PioBlock,
    #[serde(skip)]
    pio_config: pio_v1::PioConfig,
    pio_inputs: pio_v1::Inputs,
    /// HSTX. Control registers at `HSTX_CTRL_BASE`, FIFO at
    /// `HSTX_FIFO_BASE` (CPU + DMA), DREQ 52, output on GPIO12..19 via
    /// FUNCSEL 0.
    pub hstx: Hstx,
    /// PWM pad drive is constant until this quiet window's event deadline.
    #[serde(skip)]
    quiet_pwm: (u64, u64),
    pub qmi: Option<crate::qmi::Qmi>,
}

impl mimop::state::RestoreState for Sio {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        mimop::state::RestoreState::validate_restored(&self.ns_fifo)?;
        mimop::state::RestoreState::validate_restored(&self.fifo)
    }
    fn rebuild_caches(&mut self) {
        mimop::state::RestoreState::rebuild_caches(&mut self.fifo);
    }
}

impl mimop::state::RestoreState for Peripherals {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        let Self {
            apb_active: _,
            e3: _,
            e17: _,
            e28: _,
            irq_poll: _,
            window_due: _,
            apb_pads_dirty: _,
            pio_config: _,
            pio_inputs: _,
            quiet_pwm: _,
            sysctrl,
            qmi,
            sio,
            io_bank0,
            uart0,
            uart1,
            spi_bus,
            spi0,
            spi1,
            i2c0,
            i2c1,
            i2c_bus,
            strips,
            adc,
            pwm,
            timer0,
            timer1,
            pio0,
            pio1,
            pio2,
            hstx,
        } = self;
        macro_rules! check { ($($item:expr),+ $(,)?) => { $(mimop::state::RestoreState::validate_restored($item)?;)+ }; }
        strips.validate(crate::timer::SYS_CLK_HZ, 48)?;
        check!(
            sysctrl, sio, io_bank0, uart0, uart1, spi_bus, spi0, spi1, i2c0, i2c1, i2c_bus, adc,
            pwm, timer0, timer1, pio0, pio1, pio2, hstx
        );
        i2c_bus.validate_routes(spi_bus)?;
        if let Some(qmi) = qmi
            && (!qmi.flash.capacity.is_power_of_two() || qmi.flash.capacity > 1 << 24)
        {
            return Err(mimop::state::StateError::InvalidState(
                "QMI flash size mismatch".into(),
            ));
        }
        Ok(())
    }
    fn rebuild_caches(&mut self) {
        let Self {
            apb_active: _,
            e3: _,
            e17: _,
            e28: _,
            irq_poll: _,
            window_due: _,
            apb_pads_dirty: _,
            pio_config: _,
            pio_inputs: _,
            quiet_pwm,
            sysctrl,
            qmi: _,
            sio,
            io_bank0,
            uart0,
            uart1,
            spi_bus,
            spi0,
            spi1,
            i2c0,
            i2c1,
            i2c_bus,
            strips: _,
            adc,
            pwm,
            timer0,
            timer1,
            pio0,
            pio1,
            pio2,
            hstx,
        } = self;
        macro_rules! rebuild { ($($item:expr),+ $(,)?) => { $(mimop::state::RestoreState::rebuild_caches($item);)+ }; }
        *quiet_pwm = (0, 0);
        rebuild!(
            sysctrl, sio, io_bank0, uart0, uart1, spi_bus, spi0, spi1, i2c0, i2c1, i2c_bus, adc,
            pwm, timer0, timer1, pio0, pio1, pio2, hstx
        );
        self.refresh_spi_due();
        self.refresh_isolation();
    }
}

impl Peripherals {
    /// Attach to the SPI controller selected by the declared GPIOs.
    pub fn attach_spi_target(
        &mut self,
        t: Box<dyn mimop::components::spi_target::SpiTarget>,
    ) -> Result<usize, String> {
        self.i2c_bus.attach_spi_target(&mut self.spi_bus, t)
    }

    /// Attach to the I2C controller selected by the declared GPIOs.
    pub fn attach_i2c_target(
        &mut self,
        t: Box<dyn mimop::components::i2c_target::I2cTarget>,
    ) -> Result<usize, String> {
        self.i2c_bus.attach_i2c_target(&self.spi_bus, t)
    }

    pub fn attach_bus_component(
        &mut self,
        spec: &mimop::bus_component::BusComponentSpec,
    ) -> Result<usize, String> {
        if spec.model == mimop::bus_component::BusComponentModel::Aps6404 {
            self.qmi.as_mut().ok_or("QMI unavailable")?.attach_psram()?;
            return Ok(0);
        }
        self.i2c_bus.check_spi(&self.spi_bus, spec)?;
        self.spi_bus.attach(spec)
    }

    #[inline]
    fn serial_outputs(&self) -> (u64, u64) {
        if !self.io_bank0.has_serial_outputs() {
            return (0, 0);
        }
        self.active_serial_outputs()
    }
    #[inline(never)]
    fn active_serial_outputs(&self) -> (u64, u64) {
        let (out, oe) = mimop_rp_common::spi::outputs(&self.io_bank0, &self.spi0, &self.spi1);
        let (rts, enable) = self.io_bank0.rts_outputs(&self.uart0, &self.uart1);
        let vbus = self.io_bank0.func_mask(10) & 0x9249_2492_4924;
        (
            out | rts
                | if vbus != 0 && self.sysctrl.usb.vbus_enabled() {
                    vbus
                } else {
                    0
                },
            oe | enable | vbus,
        )
    }
    fn running_serial_due(&self, off: u64) -> u64 {
        gate::SERIAL.running_due(
            off,
            self.sysctrl.xosc.stable_at(),
            [&self.spi0, &self.spi1],
            &self.spi_bus,
            &self.i2c_bus,
            self.sysctrl.usb.due,
            |time| self.sysctrl.sys_clock.tick(time),
        )
    }
    pub(crate) fn refresh_spi_due(&mut self) {
        let stable = self.sysctrl.xosc.stable_at();
        let time = self
            .spi0
            .next_event(stable)
            .min(self.spi1.next_event(stable))
            .min(self.spi_bus.due());
        self.i2c_bus.set_spi_due(self.sysctrl.sys_clock.tick(time));
    }
    pub(crate) fn sync_spi(&mut self, now: u64) {
        let hz = self.sysctrl.clk_peri_hz(now).unwrap_or(0);
        let levels = raw_pad_levels(self);
        let off = self.sysctrl.clocks.off;
        self.spi_bus.sync_clocked(
            &self.io_bank0,
            levels,
            &mut self.spi0,
            &mut self.spi1,
            self.sysctrl.sys_clock.time(now),
            crate::timer::SYS_CLK_HZ,
            hz,
            [off & gate::SPI0 != 0, off & gate::SPI1 != 0],
        );
        self.refresh_spi_due();
    }
    fn i2c_pins(&self) -> u64 {
        self.io_bank0.i2c_pins(raw_pad_levels(self))
    }
    fn sync_i2c(&mut self, now: u64) {
        self.i2c_bus.sync_clocked(
            now,
            self.i2c_pins(),
            &mut self.i2c0,
            &mut self.i2c1,
            [
                self.sysctrl.clocks.off & gate::I2C0 != 0,
                self.sysctrl.clocks.off & gate::I2C1 != 0,
            ],
        );
    }

    /// Declare direct SPI/I2C/ADC/PWM register mutation or I2C RX injection.
    pub(crate) fn mark_apb_active(&mut self) {
        self.apb_active = true;
        self.irq_poll = 0;
    }

    pub fn spi0(&self) -> &Spi {
        &self.spi0
    }
    pub fn spi1(&self) -> &Spi {
        &self.spi1
    }
    pub fn i2c0(&self) -> &I2c {
        &self.i2c0
    }
    pub fn i2c1(&self) -> &I2c {
        &self.i2c1
    }
    pub fn adc(&self) -> &Adc {
        &self.adc
    }
    pub fn pwm(&self) -> &Pwm {
        debug_assert!(!self.pwm.is_lazy());
        &self.pwm
    }

    pub fn spi0_mut(&mut self) -> &mut Spi {
        self.mark_apb_active();
        &mut self.spi0
    }
    pub fn spi1_mut(&mut self) -> &mut Spi {
        self.mark_apb_active();
        &mut self.spi1
    }
    pub fn i2c0_mut(&mut self) -> &mut I2c {
        self.mark_apb_active();
        &mut self.i2c0
    }
    pub fn i2c1_mut(&mut self) -> &mut I2c {
        self.mark_apb_active();
        &mut self.i2c1
    }
    pub fn adc_mut(&mut self) -> &mut Adc {
        self.mark_apb_active();
        &mut self.adc
    }
    pub fn pwm_mut(&mut self) -> &mut Pwm {
        debug_assert!(!self.pwm.is_lazy());
        self.mark_apb_active();
        self.apb_pads_dirty = true;
        &mut self.pwm
    }

    /// Host voltage changes are consumed by the next scheduled conversion.
    pub fn set_adc_channel_mv(&mut self, channel: usize, mv: u32) {
        self.adc.set_channel_mv(channel, mv);
    }

    /// Inject an I2C RX byte, including overflow IRQs possible at reset.
    pub fn inject_i2c_rx(&mut self, index: usize, byte: u8) {
        self.mark_apb_active();
        match index {
            0 => self.i2c0.inject_rx(byte),
            1 => self.i2c1.inject_rx(byte),
            _ => panic!("I2C index out of range"),
        }
    }

    #[inline]
    fn read_timer(&mut self, index: usize, offset: u32, tick: Tick) -> u32 {
        self.timer_for_read(index).read(tick, offset)
    }

    fn timer_for_read(&mut self, index: usize) -> &mut Timer {
        if !self.sysctrl.ticks.running(2 + index) {
            self.sysctrl.leniency.record(Leniency::TimerWithoutTick);
        }
        if index == 0 {
            &mut self.timer0
        } else {
            &mut self.timer1
        }
    }

    // The bus has the instruction's tick. Wire events bound the window, and
    // FIFO changes (including ROM replies) require an escaping access, so
    // these reads see step_one's state. Settle ignores TIMELR's high latch.
    // A due clock refresh can move the wire deadline computed at entry.
    fn window_local_read(&self, region: &MmioRegion, tick: Tick) -> bool {
        use mimop_rp_common::timer::{TIMEHR, TIMELR, TIMERAWH, TIMERAWL};
        match region {
            MmioRegion::Uart { offset, .. } => {
                *offset & !3 != 0 && !self.sysctrl.uart_clock_refresh_due(tick.0)
            }
            MmioRegion::Timer {
                offset: TIMEHR | TIMELR | TIMERAWH | TIMERAWL,
                ..
            }
            | MmioRegion::Sio {
                offset: GPIO_IN | 0x050,
            } => true,
            _ => false,
        }
    }

    fn refresh_uart_clock_if_due(&mut self, now: u64) {
        self.sysctrl
            .refresh_uart_clock_if_due(&mut self.uart0, &mut self.uart1, now);
    }
}

/// RP2350 SoC system.
///
/// core0 (ARM) executes over the real bus fabric. core1 is
/// constructed but dormant until the multicore step.
pub struct Rp2350System {
    /// Chip-level resets clear values but retain warnings. Per-block RESETS
    /// bits do not clear values; that reset granularity is not modelled here.
    lenient_mmio: Option<Box<LenientMmio>>,
    variant: crate::errata::ChipVariant,
    errata: crate::errata::ErrataSet,
    e19_watchdog_hang: bool,
    pub core0: CpuCore,
    pub core1: CpuCore,
    pub bus: SimpleBus,
    /// Peripherals the per-instruction `SystemBus` (and the DMA bus
    /// view) reach, grouped so a bus view holds one `&mut` instead of
    /// one per peripheral — see [`Peripherals`].
    pub periph: Peripherals,
    /// DMA controller (16 channels on RP2350 — vs 12 on RP2040).
    ///
    /// MMIO at 0x5000_0000..0x5000_1000 is wired
    /// through `decode_mmio` / `mmio_read` / `mmio_write` so the CPU
    /// can read `N_CHANNELS` (= 16) and stage transfers via CTRL_TRIG.
    /// Bus-mastering / DREQ pacing / IRQ_2 + IRQ_3 routing are still
    /// future-work; the current wiring is sufficient for register-
    /// level visibility tests.
    pub dma: DmaControllerN<16>,
    /// Per-core NVIC (Cortex-M33 has one NVIC each). Only core0 runs here;
    /// `nvic1` is constructed but unused until the multicore step.
    pub nvic0: Nvic,
    pub nvic1: Nvic,
    /// Per-core SCS (SCB / SysTick / debug stubs).
    pub scs0: Scs,
    pub scs1: Scs,
    /// Per-core MPU (single bank, `crate::mpu`). Applied to every core
    /// access by the [`MpuCheckedBus`] decorator, which also hosts its
    /// registers.
    pub mpu0: Mpu,
    pub mpu1: Mpu,
    /// What to do with an architectural fault (UsageFault / SVCall / ...)
    /// raised by the executor. Default [`FaultPolicy::Deliver`].
    fault_policy: FaultPolicy,
    /// Structured lockup reason when a core locked up (fault that could
    /// not be taken, or a failed exception entry). Set together with
    /// `halted` / `halt_reason`.
    lockup: Option<Lockup>,
    /// True once core1 has been launched via the SDK multicore boot
    /// protocol; until then core1 is dormant and is skipped in step_one.
    core1_running: bool,
    /// A wake event clears WFE sleep and leaves the event register set.
    wfe_sleeping: [bool; 2],
    /// Per-core WFI sleep flag (ARMv8-M B2.1.2). While true, step_one
    /// skips that core exactly like a WFE sleep; only a WFI wakeup event
    /// (an asynchronous exception that would preempt with PRIMASK treated
    /// as 0, [`crate::sysexc::has_wfi_wake_event`]) clears it — SEV and
    /// the inter-core FIFO events do not.
    wfi_sleeping: [bool; 2],
    /// Raw system IRQ lines seen by each core this tick (bit n = IRQ n),
    /// rebuilt by the settle phase from the level-sensitive sources
    /// (TIMER0/1 INTS, DMA INTS0-3, the core's SIO FIFO VLD). The EPPB
    /// NMI_MASK routing samples these lines rather than the NVIC pending
    /// bits, so an NVIC_ISPR software pend never becomes an NMI.
    irq_lines: [u64; 2],
    /// Multicore boot protocol state machine (drives Core 1 launch).
    boot_protocol: Core1BootProtocol,
    boot_mode: bootrom::BootMode,
    image_loaded: bool,
    pub(crate) boot_target: Option<image_def::BootTarget>,
    /// Redundancy coprocessor (CP7) instances of both cores. Owned here rather than in each `CpuState` because core 0's
    /// coprocessor port writes both cores' salts; the executing core gets
    /// an `RcpPort` through `CoprocPorts` (see `cpu::rcp`). System reset
    /// (= reconstruction) leaves both salts invalid.
    pub rcp: Rcp,
    /// Global Exclusive Monitor (datasheet §2.1.6): one reservation per
    /// core, snooping every core / DMA / debugger write to main SRAM. See
    /// [`crate::exclusive`].
    pub global_monitor: GlobalMonitor,
    /// Decode memo shared by both cores (`crate::cpu::decode_cache`):
    /// tagged by the raw encoding, so it needs no invalidation and is not
    /// architectural state (snapshots / reset need not touch it).
    decode_cache: DecodeCache,
    block_cache: BlockCache<Rp2350M33>,
    chain_probes: [ChainProbe; 2],
    quantum: dual_quantum::Scheduler,
    dma_blocked_write: Option<(usize, u32)>,
    /// GPIO0-31 state after FUNCSEL resolution (what the pads drive).
    pub resolved_gpio: GpioState,
    /// GPIO32-47 state after FUNCSEL resolution (hi bank pads).
    ///
    /// Only the low 16 bits are meaningful (bit `i` = pin `32 + i`).
    pub resolved_gpio_hi: GpioState,
    gpio_dirty: bool,
    /// The most recent CPU instruction touched MMIO or entered a fault path.
    batch_break: bool,
    /// Ticks executed through the CPU-only batch path of `run_until`
    /// (diagnostic; lets tests check the batch path actually runs).
    batched_ticks: u64,
    /// Number of CPU-only windows opened by `run_until` so far (diagnostic).
    batch_windows: u64,
    fused_ticks: u64,
    block_ticks: u64,
    /// Ticks skipped in O(1) because every running core slept. Diagnostic only.
    asleep_skipped_ticks: u64,
    /// Entries into a fused awake-core loop (`run_single_quiet` / `run_dual_quiet`).
    quiet_loop_entries: u64,
    /// Ticks skipped by fast-forwarding a proven PIO status polling loop.
    poll_ff_ticks: u64,
    /// Sticky hint that a quiet window saw a pollable PIO read. `run_cpu_only_ticks`
    /// re-reads it before every fused entry, so arming at a tick boundary
    /// continues the SAME window with the fast-forwarding instantiation.
    poll_ff_armed: bool,
    poll_ff_backoff: PollFfBackoff,
    /// Most recent successful poll proof, reused across short windows.
    poll_lap_cache: Option<Box<PollLapMemo>>,
    fused_dual_ticks: u64,
    batch_exits: u64,
    pub current_tick: Tick,
    halted: bool,
    halt_reason: Option<String>,
    /// Low-overhead instruction-level profiling counters.
    ///
    /// Always present (size ≈ 80 bytes); per-step `inc_*` calls compile to
    /// no-ops unless the crate is built with `--features profile`. Exposed
    /// as `pub` so the Pico 2 / XIAO RP2350 board crates can route
    /// `profile_json()` through `self.system.profile.to_json()` without
    /// extra accessors. Mirrors `mimop_rp2040::system::Rp2040System::profile`.
    pub profile: ProfileCounters,
}

/// How [`Rp2350System`] handles an architectural fault raised by an
/// instruction (UsageFault UNDEFINSTR / INVSTATE / NOCP / UNALIGNED /
/// DIVBYZERO / STKOF, precise BusFault, MemManage IACCVIOL, SVCall — see
/// [`crate::sysexc::classify`]), by an exception return (UNSTKERR), or by
/// the RCP (NMI on both cores). Emulator stops (BKPT, unimplemented
/// instructions, bus errors at addresses silicon would answer, a stalled
/// RCP port) always halt.
///
/// The type is shared with the board layer
/// ([`mimop::board::FaultPolicy`]) so board crates and the CLI
/// (`--fault-policy`) select it through `BoardTrait::set_fault_policy`.
pub use mimop::board::FaultPolicy;

/// Sample the lo-bank pads from the resolved GPIO state.
#[inline(always)]
fn gpio_pin_level_lo_of(resolved_gpio: &GpioState) -> u32 {
    let oe = resolved_gpio.oe();
    (resolved_gpio.out() & oe) | (resolved_gpio.input() & !oe)
}

/// Re-derive pad output state from SIO GPIO + PIO0/1/2 + IO_BANK0 FUNCSEL.
///
/// Per-pin: the IO_BANK0 FUNCSEL field selects exactly one peripheral
/// to drive the pad (FUNCSEL is 1-pin-1-source on real silicon — no
/// OR-merge between SIO and PIO on the same pin).
/// - FUNCSEL=SIO (5)  → `sio.gpio` / `sio.gpio_hi`.
/// - FUNCSEL=PIO0 (6) → `pio0.gpio_out()`/`gpio_oe()`.
/// - FUNCSEL=PIO1 (7) → `pio1.gpio_out()`/`gpio_oe()`.
/// - FUNCSEL=PIO2 (8) → `pio2.gpio_out()`/`gpio_oe()`.
/// - FUNCSEL=HSTX (0) on GPIO12..19 → HSTX output `pin - 12`, end-of-
///   cycle (N) level, OE forced on. FUNCSEL 0 on other pins: undriven.
/// - FUNCSEL=PWM (4) → PWM slice output when enabled.
/// - anything else (NULL=0x1F, UART, SPI, …) → undriven.
///
/// Both banks are resolved:
/// - lo bank (GPIO0-31) → `resolved_gpio`. The Pico 2 LED is GPIO25.
/// - hi bank (GPIO32-47) → `resolved_gpio_hi`. Hi-bank pin `32 + i`
///   is encoded at bit `i` of the hi `GpioState` (matches the SIO
///   `GPIO_HI_*` register layout — bit 0 == GPIO32).
///
/// Each PIO block sees GPIO0–31 or GPIO16–47 according to GPIOBASE.
///
/// Note: a single `step_one` tick may invoke this up to twice when a
/// PIO block is due AND CPU/DMA has dirtied the SIO bank in the same
/// tick (pre-resolve for the PIO input snapshot, plus the
/// unconditional post-PIO re-resolve). The `gpio_resolves` profile
/// counter therefore can exceed `total_steps`.
#[inline(always)]
fn resolve_gpio_with(
    periph: &Peripherals,
    resolved_gpio: &mut GpioState,
    resolved_gpio_hi: &mut GpioState,
    profile: &mut ProfileCounters,
) {
    resolve_gpio_inner::<true>(periph, resolved_gpio, resolved_gpio_hi, profile);
    let (out, oe) = periph.io_bank0.drive(
        banks(resolved_gpio.out(), resolved_gpio_hi.out()),
        banks(resolved_gpio.oe(), resolved_gpio_hi.oe()),
    );
    let (out, oe) = periph.io_bank0.pads.drive(out, oe);
    resolved_gpio.set_out(out as u32);
    resolved_gpio.set_oe(oe as u32);
    resolved_gpio_hi.set_out((out >> 32) as u32);
    resolved_gpio_hi.set_oe((oe >> 32) as u32);
}
// Bare-register fixtures bypass gpio_init. RP2350 §§9.7, 9.11.3
// require removing ISO and enabling the input buffer explicitly.
#[cfg(test)]
fn enable_pads(s: &mut Rp2350System, pins: &[u32]) {
    for pin in pins {
        sysctrl::write(
            &mut s.periph,
            0x4003_8004 + pin * 4,
            0x56,
            WriteKind::Normal,
            s.current_tick.0,
        );
    }
}

fn banks(lo: u32, hi: u32) -> u64 {
    u64::from(lo) | (u64::from(hi) << 32)
}
impl Peripherals {
    pub(crate) fn configure_pad(&mut self, off: u32, cfg: u32, now: u64) {
        if !(4..=192).contains(&off) {
            return;
        }
        let mut lo = GpioState::default();
        let mut hi = GpioState::default();
        resolve_gpio_with(self, &mut lo, &mut hi, &mut ProfileCounters::default());
        let out = banks(lo.out(), hi.out());
        let oe = banks(lo.oe(), hi.oe());
        let previous = (out & oe) | (banks(self.sio.gpio.input(), self.sio.gpio_hi.input()) & !oe);
        self.io_bank0
            .pads
            .configure(off / 4 - 1, cfg, out, oe, previous);
        self.refresh_pad_input(previous);
        self.sample_modem(now);
    }
    fn refresh_pad_input(&mut self, previous: u64) {
        let input = self.io_bank0.pads.floating(previous);
        self.sio.gpio.set_input(input as u32);
        self.sio.gpio_hi.set_input((input >> 32) as u32 & 0xffff);
    }
    fn gpio_ns_mask(&self) -> u64 {
        let access = &self.sysctrl.rom.accessctrl;
        banks(access.read(0xc), access.read(0x10))
    }
    fn write_io(&mut self, addr: u32, value: u32, kind: WriteKind, now: u64) {
        // The SDK and Embassy acknowledge stale edges before arming INTE.
        // When sampling was idle the W1C must also establish the pad baseline.
        let intr = (0x4002_8230..0x4002_8248).contains(&addr);
        if intr && !self.io_bank0.irq_enabled() {
            let external = banks(self.sio.gpio.input(), self.sio.gpio_hi.input());
            let pads = raw_pad_levels(self);
            let time = self.sysctrl.sys_clock.time(now);
            self.io_bank0
                .sample_with_uart(pads, external, time, [&self.uart0, &self.uart1]);
        }
        // RP2350 §9.11.1. INTR edges are W1C. As for DMA, aliases pass the mask through.
        let effective = if intr || kind == WriteKind::Normal {
            value
        } else {
            kind.apply(self.io_bank0.read(addr), value)
        };
        let effective = if addr < IO_BANK0_BASE + 48 * 8 && addr & 7 == 4 {
            self.filter_function((addr - IO_BANK0_BASE) / 8, effective)
        } else {
            effective
        };
        self.io_bank0.write(addr, effective);
        self.record_pio_inputs(now);
        self.sample_modem(now);
    }
    #[inline(never)]
    fn sample_modem(&mut self, now: u64) {
        let levels = raw_pad_levels(self);
        let time = self.sysctrl.sys_clock.time(now);
        self.io_bank0
            .sample_uart_inputs(time, levels, &mut self.uart0, &mut self.uart1);
    }
    fn read_io(&self, addr: u32) -> u32 {
        let offset = addr - IO_BANK0_BASE;
        if (0x200..0x230).contains(&offset) {
            return self.io_bank0.summary(offset, self.gpio_ns_mask());
        }
        self.io_bank0.read_with_status(addr, || {
            let mut lo = GpioState::default();
            let mut hi = GpioState::default();
            resolve_gpio_inner::<true>(self, &mut lo, &mut hi, &mut ProfileCounters::default());
            (
                banks(lo.out(), hi.out()),
                banks(lo.oe(), hi.oe()),
                banks(self.sio.gpio.input(), self.sio.gpio_hi.input()),
            )
        })
    }
}

/// CPU and DMA PWM/IO_BANK0 writes escape before the next quiet resolve.
/// `PWM` is the window's compile-time PWM pad drive: a runtime branch here
/// moved the codegen of every fused loop (rp2350/dualcore_idle +3.9% Ir/tick).
#[inline(always)]
fn resolve_gpio_quiet<const PWM: bool>(
    periph: &Peripherals,
    resolved_gpio: &mut GpioState,
    resolved_gpio_hi: &mut GpioState,
    profile: &mut ProfileCounters,
) {
    if !PWM {
        debug_assert_eq!(periph.quiet_pwm, (0, 0));
    }
    resolve_gpio_inner::<false>(periph, resolved_gpio, resolved_gpio_hi, profile);
    if PWM {
        apply_quiet_pwm(periph.quiet_pwm, resolved_gpio, resolved_gpio_hi);
    }
}

/// Only PWM instantiations of the fused loops call this, and only on a dirty
/// resolve; out of line so it does not grow their loop bodies.
#[cold]
#[inline(never)]
fn apply_quiet_pwm(
    (out, oe): (u64, u64),
    resolved_gpio: &mut GpioState,
    resolved_gpio_hi: &mut GpioState,
) {
    resolved_gpio.set_out(resolved_gpio.out() | out as u32);
    resolved_gpio.set_oe(resolved_gpio.oe() | oe as u32);
    resolved_gpio_hi.set_out(resolved_gpio_hi.out() | (out >> 32) as u32);
    resolved_gpio_hi.set_oe(resolved_gpio_hi.oe() | (oe >> 32) as u32);
}

#[cold]
#[inline(never)]
fn quiet_pwm_masks(periph: &Peripherals) -> (u64, u64) {
    if !periph.pwm.has_any_enabled() {
        return (0, 0);
    }
    let mask = periph.io_bank0.func_mask(FUNCSEL_PWM);
    if mask == 0 {
        return (0, 0);
    }
    let (out, oe) = periph.pwm.gpio_outputs_rp2350();
    let mask = mask & ((1u64 << 48) - 1);
    (out & oe & mask, oe & mask)
}

#[cfg(debug_assertions)]
fn debug_assert_quiet_pwm(periph: &Peripherals, now: u64) {
    if periph.pwm.is_lazy() {
        let mask = periph.io_bank0.func_mask(FUNCSEL_PWM) & ((1u64 << 48) - 1);
        let (out, oe) = periph.pwm.lazy_outputs_at(now);
        debug_assert_eq!(periph.quiet_pwm, (out & oe & mask, oe & mask));
    }
}

#[inline(always)]
fn resolve_gpio_inner<const PWM: bool>(
    periph: &Peripherals,
    resolved_gpio: &mut GpioState,
    resolved_gpio_hi: &mut GpioState,
    profile: &mut ProfileCounters,
) {
    profile.inc_gpio_resolves();
    if periph.relocated() {
        let pwm = if PWM { quiet_pwm_masks(periph) } else { (0, 0) };
        return QuietGpioResolve::fixed(periph, pwm).settle_shifted(
            periph,
            resolved_gpio,
            resolved_gpio_hi,
        );
    }
    let sio_out = periph.sio.gpio.out();
    let sio_oe = periph.sio.gpio.oe();
    let pio0_out = periph.pio0.gpio_out();
    let pio0_oe = periph.pio0.gpio_oe();
    let pio1_out = periph.pio1.gpio_out();
    let pio1_oe = periph.pio1.gpio_oe();
    let pio2_out = periph.pio2.gpio_out();
    let pio2_oe = periph.pio2.gpio_oe();
    let hstx_out = (periph.hstx.pad_n() as u32) << HSTX_FIRST_GPIO;
    let hstx_pins = ((1u32 << HSTX_PIN_COUNT) - 1) << HSTX_FIRST_GPIO;

    let sio_mask = periph.io_bank0.func_mask(FUNCSEL_SIO) as u32;
    let pio0_mask = periph.io_bank0.func_mask(FUNCSEL_PIO0) as u32;
    let pio1_mask = periph.io_bank0.func_mask(FUNCSEL_PIO1) as u32;
    let pio2_mask = periph.io_bank0.func_mask(FUNCSEL_PIO2) as u32;
    // FUNCSEL 0 drives HSTX only on its eight GPIO pins.
    let hstx_mask = (periph.io_bank0.func_mask(FUNCSEL_HSTX) as u32) & hstx_pins;
    let pwm_mask = if PWM {
        periph.io_bank0.func_mask(FUNCSEL_PWM)
    } else {
        0
    };
    let (pwm_out, pwm_oe) = if pwm_mask != 0 && periph.pwm.has_any_enabled() {
        periph.pwm.gpio_outputs_rp2350()
    } else {
        (0, 0)
    };
    let spi = periph.serial_outputs();
    let pwm_out = pwm_out | spi.0;
    let pwm_lo = ((pwm_mask & pwm_oe) | spi.1) as u32;
    let lo_out = (sio_out & sio_mask)
        | (pio0_out & pio0_mask)
        | (pio1_out & pio1_mask)
        | (pio2_out & pio2_mask)
        | (hstx_out & hstx_mask)
        | (pwm_out as u32 & pwm_lo);
    let lo_oe = (sio_oe & sio_mask)
        | (pio0_oe & pio0_mask)
        | (pio1_oe & pio1_mask)
        | (pio2_oe & pio2_mask)
        | hstx_mask
        | pwm_lo;
    resolved_gpio.set_out(lo_out);
    resolved_gpio.set_oe(lo_oe);

    let hi_sio_mask = (periph.io_bank0.func_mask(FUNCSEL_SIO) >> 32) as u32 & 0xFFFF;
    let pwm_hi = (((pwm_mask & pwm_oe) | spi.1) >> 32) as u32 & 0xffff;
    resolved_gpio_hi
        .set_out((periph.sio.gpio_hi.out() & hi_sio_mask) | ((pwm_out >> 32) as u32 & pwm_hi));
    resolved_gpio_hi.set_oe((periph.sio.gpio_hi.oe() & hi_sio_mask) | pwm_hi);
}

fn sio_pad_input(periph: &Peripherals, offset: u32) -> Option<u32> {
    if !matches!(offset, 0x004 | 0x008) {
        return None;
    }
    let levels = pad_levels(periph);
    Some(if offset == 4 {
        levels as u32
    } else {
        (levels >> 32) as u32
    })
}

fn pad_levels(periph: &Peripherals) -> u64 {
    periph.io_bank0.inputs(raw_pad_levels(periph))
}

fn raw_pad_levels(periph: &Peripherals) -> u64 {
    // Readback observes the current pad drive; silicon's two-cycle input
    // synchronizer is outside this model's instruction-level timing.
    // Resolve into scratch state so the hot resolve path stays untouched;
    // reads of GPIO_IN are rare compared with resolves.
    let mut lo = GpioState::default();
    let mut hi = GpioState::default();
    resolve_gpio_with(periph, &mut lo, &mut hi, &mut ProfileCounters::default());
    lo.set_input(periph.sio.gpio.input());
    hi.set_input(periph.sio.gpio_hi.input());
    banks(
        gpio_pin_level_lo_of(&lo),
        gpio_pin_level_lo_of(&hi) & 0xffff,
    )
}

#[cfg(test)]
mod qspi_ss_tests {
    use super::*;

    #[test]
    fn bootsel_samples_qspi_ss_with_output_overrides() {
        let mut sys = Rp2350System::new();
        sys.periph.qmi = Some(crate::qmi::Qmi::default());
        assert!(sys.periph.sio_debug_read(0, 8) & (1 << 27) != 0);
        sys.periph.sysctrl.rom.bootsel = true;
        assert!(sys.periph.sio_debug_read(0, 8) & (1 << 27) == 0);
        sys.periph.sysctrl.rom.bootsel = false;
        sysctrl::write(&mut sys.periph, 0x4003_001c, 2 << 12, WriteKind::Normal, 0);
        assert!(sys.periph.sio_debug_read(0, 8) & (1 << 27) == 0);
        sysctrl::write(&mut sys.periph, 0x4003_001c, 3 << 12, WriteKind::Normal, 0);
        assert!(sys.periph.sio_debug_read(0, 8) & (1 << 27) != 0);
    }

    #[test]
    fn xip_load_uses_nor_protocol_after_format_change() {
        let mut sys = Rp2350System::new();
        sys.periph.qmi = Some(crate::qmi::Qmi::default());
        sys.bus.xip_mut().load(0x1000_0000, &[0x42, 0, 0, 0]);
        sys.bus
            .sram_mut()
            .load(0x2000_0000, &0x6808u16.to_le_bytes());
        let CpuCore::Arm(core) = &mut sys.core0 else {
            unreachable!()
        };
        core.reg.set_pc(0x2000_0000);
        core.reg.set_sp_main(0x2008_0000);
        core.reg.r[1] = 0x1000_0000;
        assert!(sys.step_one());
        let CpuCore::Arm(core) = &mut sys.core0 else {
            unreachable!()
        };
        assert_eq!(core.reg.r[0], 0x42);
        core.reg.set_pc(0x2000_0000);
        sys.periph.qmi.as_mut().unwrap().write_mapped(
            &mut sys.bus,
            0x14,
            0xa0fe,
            mimop::components::spi_nor::LineLevels::default(),
        );
        assert_eq!(sys.bus.xip().size(), 0);
        assert!(sys.step_one());
        let CpuCore::Arm(core) = &mut sys.core0 else {
            unreachable!()
        };
        assert_ne!(core.reg.r[0], 0x42);
        core.reg.set_pc(0x2000_0000);
        core.reg.r[1] = 0x1d00_0000;
        assert!(sys.step_one());
        let CpuCore::Arm(core) = &sys.core0 else {
            unreachable!()
        };
        assert_eq!(core.reg.r[0], 0xffff_ffff);
    }

    #[test]
    fn direct_flash_program_requires_invalidation_for_xip_fetch() {
        let mut sys = Rp2350System::new();
        sys.periph.qmi = Some(crate::qmi::Qmi::default());
        sys.bus
            .xip_mut()
            .load(0x1000_0000, &0x2001u16.to_le_bytes());
        let CpuCore::Arm(core) = &mut sys.core0 else {
            unreachable!()
        };
        core.reg.set_pc(0x1000_0000);
        core.reg.set_sp_main(0x2008_0000);
        assert!(sys.step_one());
        let CpuCore::Arm(core) = &mut sys.core0 else {
            unreachable!()
        };
        assert_eq!(core.reg.r[0], 1);
        core.reg.set_pc(0x1000_0000);

        let qmi = sys.periph.qmi.as_mut().unwrap();
        let lines = mimop::components::spi_nor::LineLevels::default();
        for command in [&[0x06u8][..], &[0x02u8, 0, 0, 0, 0][..]] {
            qmi.write_mapped(&mut sys.bus, 0, 5, lines);
            for &byte in command {
                qmi.write_mapped(&mut sys.bus, 4, u32::from(byte) | (1 << 20), lines);
            }
            qmi.write_mapped(&mut sys.bus, 0, 0, lines);
        }
        // RP2350 §4.4.1.1. Bypass sees the new instruction before invalidation.
        assert_eq!(qmi.read_alias::<1>(&mut sys.bus, 0x14000000), Some([0]));
        assert!(sys.step_one());
        let CpuCore::Arm(core) = &mut sys.core0 else {
            unreachable!()
        };
        assert_eq!(core.reg.r[0], 1);
        core.reg.set_pc(0x10000000);
        sys.periph
            .qmi
            .as_mut()
            .unwrap()
            .maintain(&mut sys.bus, 0x18000002);
        assert!(sys.step_one());
        let CpuCore::Arm(core) = &sys.core0 else {
            unreachable!()
        };
        assert_eq!(core.reg.r[0], 0);
    }
}

impl Peripherals {
    /// Show the LED chains the pads at `tick`, inside an execution window.
    #[cold]
    #[inline(never)]
    fn sample_strips(&mut self, tick: Tick, gpio: &GpioState, gpio_hi: &GpioState) {
        self.strips.sample(
            self.sysctrl.sys_clock.time(tick.0),
            banks(gpio_pin_level_lo_of(gpio), gpio_pin_level_lo_of(gpio_hi)),
        );
    }
    /// Side-effect-free SIO read with the same pad view as CPU reads.
    pub fn sio_debug_read(&self, core_id: u32, offset: u32) -> u32 {
        let value =
            sio_pad_input(self, offset).unwrap_or_else(|| self.sio.debug_read(core_id, offset));
        // §3.1.11: GPIO_HI_IN samples CSn even without QMI activity.
        if offset == 0x008 {
            (value & 0xffff) | (self.sysctrl.io_qspi.pins.inputs(self.qspi_source()) << 24)
        } else {
            value
        }
    }
}

/// Non-PIO GPIO inputs are fixed for one quiet window. CPU writes to SIO,
/// IO_BANK0 and HSTX exit; active HSTX and DMA refuse the window.
#[derive(Clone, Copy)]
struct QuietGpioResolve {
    base_out: u32,
    base_oe: u32,
    pio_masks: [u32; 3],
    hi_out: u32,
    hi_oe: u32,
    relocated: bool,
    primed: bool,
    /// Whether PIO drives a pin of an LED chain, which then takes every change.
    strips: bool,
}

impl QuietGpioResolve {
    fn catch_up_single(
        &mut self,
        p: &mut Peripherals,
        reached: Tick,
        gpio: &mut GpioState,
        gpio_hi: &mut GpioState,
        profile: &mut ProfileCounters,
    ) {
        if self.relocated || self.strips {
            return;
        }
        let due = [&p.pio0, &p.pio1, &p.pio2].map(|block| block.next_due_or_max() <= reached.0);
        let (block, mask) = match due {
            [true, false, false] => (&mut p.pio0, self.pio_masks[0]),
            [false, true, false] => (&mut p.pio1, self.pio_masks[1]),
            [false, false, true] => (&mut p.pio2, self.pio_masks[2]),
            _ => return,
        };
        // FUNCSEL is exclusive. After priming, all levels outside this
        // block's mask already include every fixed source and external input.
        let fixed = gpio_pin_level_lo_of(gpio) & !mask;
        let input = gpio.input();
        let cycles = block.run_fast_until(reached, |out, oe| {
            fixed | (((out & oe) | (input & !oe)) & mask)
        });
        if cycles != 0 {
            // The final settle counts one of the post-PIO resolves.
            profile.lazy_pwm_pio_post_resolves(cycles);
            profile.add_gpio_resolves(cycles - 1);
            self.settle::<false>(
                p,
                #[cfg(debug_assertions)]
                reached.0,
                gpio,
                gpio_hi,
                profile,
            );
        }
    }

    fn new<const PWM: bool>(periph: &Peripherals, #[cfg(debug_assertions)] now: u64) -> Self {
        #[cfg(debug_assertions)]
        if PWM {
            debug_assert_quiet_pwm(periph, now);
        }
        Self::fixed(periph, if PWM { periph.quiet_pwm } else { (0, 0) })
    }
    fn fixed(periph: &Peripherals, (pwm_out, pwm_oe): (u64, u64)) -> Self {
        let spi = periph.serial_outputs();
        let (pwm_out, pwm_oe) = (pwm_out | spi.0, pwm_oe | spi.1);
        let hstx_pins = ((1u32 << HSTX_PIN_COUNT) - 1) << HSTX_FIRST_GPIO;
        let sio_mask = periph.io_bank0.func_mask(FUNCSEL_SIO) as u32;
        let hstx_mask = (periph.io_bank0.func_mask(FUNCSEL_HSTX) as u32) & hstx_pins;
        let hi_sio_mask = (periph.io_bank0.func_mask(FUNCSEL_SIO) >> 32) as u32 & 0xFFFF;

        Self {
            base_out: (periph.sio.gpio.out() & sio_mask)
                | (((periph.hstx.pad_n() as u32) << HSTX_FIRST_GPIO) & hstx_mask)
                | pwm_out as u32,
            base_oe: (periph.sio.gpio.oe() & sio_mask) | hstx_mask | pwm_oe as u32,
            pio_masks: [
                periph.io_bank0.func_mask(FUNCSEL_PIO0) as u32,
                periph.io_bank0.func_mask(FUNCSEL_PIO1) as u32,
                periph.io_bank0.func_mask(FUNCSEL_PIO2) as u32,
            ],
            hi_out: (periph.sio.gpio_hi.out() & hi_sio_mask) | (pwm_out >> 32) as u32,
            hi_oe: (periph.sio.gpio_hi.oe() & hi_sio_mask) | (pwm_oe >> 32) as u32,
            relocated: periph.relocated(),
            primed: false,
            strips: periph.strips.pins().any(|pin| {
                matches!(
                    periph.io_bank0.funcsel(pin.into()),
                    FUNCSEL_PIO0..=FUNCSEL_PIO2
                )
            }),
        }
    }

    #[inline(always)]
    fn settle<const PWM: bool>(
        &mut self,
        periph: &Peripherals,
        #[cfg(debug_assertions)] now: u64,
        gpio: &mut GpioState,
        gpio_hi: &mut GpioState,
        profile: &mut ProfileCounters,
    ) {
        #[cfg(debug_assertions)]
        if PWM {
            debug_assert_quiet_pwm(periph, now);
        }
        // Count the same post-PIO resolve as step_one, even when its output
        // writes can be skipped. The first call also picks up host pokes.
        profile.inc_gpio_resolves();
        if self.relocated {
            return self.settle_shifted(periph, gpio, gpio_hi);
        }
        let out = self.base_out
            | (periph.pio0.gpio_out() & self.pio_masks[0])
            | (periph.pio1.gpio_out() & self.pio_masks[1])
            | (periph.pio2.gpio_out() & self.pio_masks[2]);
        let oe = self.base_oe
            | (periph.pio0.gpio_oe() & self.pio_masks[0])
            | (periph.pio1.gpio_oe() & self.pio_masks[1])
            | (periph.pio2.gpio_oe() & self.pio_masks[2]);
        if self.primed && out == gpio.out() && oe == gpio.oe() {
            return;
        }
        self.primed = true;
        gpio.set_out(out);
        gpio.set_oe(oe);
        gpio_hi.set_out(self.hi_out);
        gpio_hi.set_oe(self.hi_oe);
    }
}

#[inline(always)]
fn pio_next_due(periph: &Peripherals) -> u64 {
    periph
        .pio0
        .next_due_or_max()
        .min(periph.pio1.next_due_or_max())
        .min(periph.pio2.next_due_or_max())
}

/// Before the next PIO step, SRAM transfers cannot change DREQ. With no
/// settle work, only completion can change which channel wins arbitration.
#[inline(never)]
fn dma_sram_burst<L>(inner: &mut QuietBus<'_, L>, slots: u64) -> u64 {
    debug_assert!(!inner.dma.has_pending_settle());
    if !inner.dma.can_burst() {
        return 0;
    }
    let Some((channel, t)) = inner
        .dma
        .peek_inline(|treq| dreq_asserted(inner.periph, treq))
    else {
        return 0;
    };
    let remaining = inner.dma.remaining(channel);
    let k = slots.min(u64::from(remaining.saturating_sub(1))) as u32;
    let ram = inner.bus.sram_mut();
    let size = t.data_size;
    if k < 2 || ram.is_read_only() || (ram.base() | t.read_addr | t.write_addr) & (size - 1) != 0 {
        return 0;
    }
    let endpoint = |addr: u32, incr: bool| {
        let offset = addr.checked_sub(ram.base())?;
        let len = size.checked_mul(if incr { k } else { 1 })?;
        (addr >> 28 == 2
            && len <= 0x3000_0000 - addr
            && u64::from(offset) + u64::from(len) <= ram.as_slice().len() as u64)
            .then_some((offset as usize, len))
    };
    let Some((src, _)) = endpoint(t.read_addr, t.incr_read) else {
        return 0;
    };
    let Some((dst, written)) = endpoint(t.write_addr, t.incr_write) else {
        return 0;
    };

    // A later read can depend on an earlier write, even for aligned words.
    fn transfer<const N: usize>(bytes: &mut [u8], src: usize, dst: usize, t: &DmaTransfer, k: u32) {
        let units = bytes.as_chunks_mut::<N>().0;
        let (mut read, mut write) = (src / N, dst / N);
        for _ in 0..k {
            units[write] = units[read];
            read += usize::from(t.incr_read);
            write += usize::from(t.incr_write);
        }
    }
    let bytes = ram.as_mut_slice();
    // Forward overlap must observe words already written by this burst.
    if t.incr_read && t.incr_write && (dst <= src || dst >= src + written as usize) {
        bytes.copy_within(src..src + written as usize, dst);
    } else {
        match size {
            1 => transfer::<1>(bytes, src, dst, &t, k),
            2 => transfer::<2>(bytes, src, dst, &t, k),
            4 => transfer::<4>(bytes, src, dst, &t, k),
            _ => return 0,
        }
    }
    // dma_horizon excludes reserved granules throughout this chain.
    debug_assert!(!inner.monitor.dma_would_clear(t.write_addr, written));
    inner.dma.commit_transfers(channel, k);
    u64::from(k)
}

// BlockBus declines MMIO and SIO before any effect. Without DMA or routed
// PIO IRQs, only other SMs can observe the intervening pin changes. They
// must all sample the same pads before each due tick's GPIO settle.
#[inline(never)]
fn catch_up_pio<const DMA: bool, const PWM: bool, L>(
    inner: &mut QuietBus<'_, L>,
    reached: Tick,
    mut next_pio: u64,
    batch_dma_next: &mut u64,
    mut quiet_gpio: Option<QuietGpioResolve>,
    gpio: &mut GpioState,
    gpio_hi: &mut GpioState,
    profile: &mut ProfileCounters,
) -> (u64, Option<QuietGpioResolve>) {
    // DMA must see every DREQ transition, including a wake on an idle slot.
    let mut try_single = !DMA && !PWM;
    while next_pio <= reached.0 {
        if try_single && !inner.effects.gpio_dirty && quiet_gpio.as_ref().unwrap().primed {
            try_single = false;
            quiet_gpio.as_mut().unwrap().catch_up_single(
                inner.periph,
                reached,
                gpio,
                gpio_hi,
                profile,
            );
            next_pio = pio_next_due(inner.periph);
            if next_pio > reached.0 {
                break;
            }
        }
        if DMA && next_pio == *batch_dma_next && !inner.effects.gpio_dirty {
            let limit = pio_next_due(inner.periph).min(reached.0.saturating_add(1));
            let slots = limit - next_pio;
            if slots >= 2 {
                let count = dma_sram_burst(inner, slots);
                if count != 0 {
                    // The next slot is at or before the first possible PIO step.
                    next_pio += count;
                    *batch_dma_next = next_pio;
                    continue;
                }
            }
        }
        let due = next_pio;
        let escaped = quiet_tick_tail::<DMA, PWM, _>(
            inner,
            Tick(due),
            true,
            gpio,
            gpio_hi,
            profile,
            &mut next_pio,
            &mut quiet_gpio,
            batch_dma_next,
        );
        // dma_horizon admission must exclude escaping slots throughout catch-up.
        assert!(
            !escaped && next_pio > due,
            "dma_horizon admission violated at tick {due}"
        );
    }
    (next_pio, quiet_gpio)
}

/// The combined PIO/DMA bound is exact unless every due SM is delaying.
/// BlockBus excludes MMIO and SIO, and delays cannot change DREQ or pins.
fn chain_deadline(p: &Peripherals, end: u64, next_pio: u64, dma: u64) -> u64 {
    let bound = end.min(next_pio);
    if bound == end
        || bound == dma
        || p.pio0.next_is_instruction_at(bound)
        || p.pio1.next_is_instruction_at(bound)
        || p.pio2.next_is_instruction_at(bound)
    {
        return bound;
    }
    end.min(dma)
        .min(p.pio0.next_non_delay_or_max())
        .min(p.pio1.next_non_delay_or_max())
        .min(p.pio2.next_non_delay_or_max())
}

/// Outlined so that lap validation keeps its address checks inline.
#[inline(never)]
fn peek_poll_word(block: &PioBlock, offset: u32) -> Option<u32> {
    block.poll_peek(offset)
}

/// Value of a naturally aligned CPU read of `width` bytes at `address` when
/// it is a pollable PIO register (any alias window), else `None`. Mirrors
/// `SystemBus::read8/16/32` -> `route_read32`.
fn poll_value(periph: &Peripherals, address: u32, width: u32) -> Option<u32> {
    if !matches!(width, 1 | 2 | 4) || !address.is_multiple_of(width) {
        return None;
    }
    let word_address = address & !3;
    let word = if word_address == SIO_BASE + GPIO_IN {
        // The value of a Secure read once the input synchroniser has settled.
        pad_levels(periph) as u32
    } else {
        let index = SystemBus::<CoreBusBinding<'_>>::direct_pio_index(word_address)?;
        let offset = word_address & 0xFFF;
        let block = match index {
            0 => &periph.pio0,
            1 => &periph.pio1,
            _ => &periph.pio2,
        };
        peek_poll_word(block, offset)?
    };
    match width {
        4 => Some(word),
        2 => Some((word >> (((address >> 1) & 1) * 16)) & 0xFFFF),
        1 => Some((word >> ((address & 3) * 8)) & 0xFF),
        // Width is checked above; `None` instead of `unreachable!()` keeps
        // the proof helper panic-free on an unexpected encoding.
        _ => None,
    }
}

/// Bus for proving a polling lap on a cloned `CpuState`: allows exactly one
/// read of a pollable PIO register and fails every other access.
struct PollProbeBus<'a> {
    bus: &'a SimpleBus,
    periph: &'a Peripherals,
    /// (address, width, value) of the one allowed read.
    read: Option<(u32, u32, u32)>,
    violation: bool,
}

impl PollProbeBus<'_> {
    fn poll_read(&mut self, address: u32, width: u32) -> Result<u32, BusError> {
        if self.read.is_none()
            && let Some(value) = poll_value(self.periph, address, width)
        {
            self.read = Some((address, width, value));
            Ok(value)
        } else {
            self.violation = true;
            Err(BusError::Unmapped { address })
        }
    }
}

impl BusAccessor<()> for PollProbeBus<'_> {
    fn read8(&mut self, _ctx: &(), address: u32) -> Result<u8, BusError> {
        self.poll_read(address, 1).map(|value| value as u8)
    }

    fn read16(&mut self, _ctx: &(), address: u32) -> Result<u16, BusError> {
        self.poll_read(address, 2).map(|value| value as u16)
    }

    fn read32(&mut self, _ctx: &(), address: u32) -> Result<u32, BusError> {
        self.poll_read(address, 4)
    }

    fn read_sysreg32(&mut self, _ctx: &(), address: u32) -> Result<u32, BusError> {
        self.violation = true;
        Err(BusError::Unmapped { address })
    }

    fn write8(&mut self, _ctx: &(), address: u32, _value: u8) -> Result<(), BusError> {
        self.violation = true;
        Err(BusError::Unmapped { address })
    }

    fn write16(&mut self, _ctx: &(), address: u32, _value: u16) -> Result<(), BusError> {
        self.violation = true;
        Err(BusError::Unmapped { address })
    }

    fn write32(&mut self, _ctx: &(), address: u32, _value: u32) -> Result<(), BusError> {
        self.violation = true;
        Err(BusError::Unmapped { address })
    }

    fn probe(
        &self,
        _ctx: &(),
        address: u32,
        _width: AccessWidth,
        _kind: BusAccessKind,
    ) -> Result<(), BusError> {
        Err(BusError::Unmapped { address })
    }

    fn probe_words(
        &self,
        _ctx: &(),
        address: u32,
        _count: u32,
        _kind: BusAccessKind,
    ) -> Result<(), BusError> {
        Err(BusError::Unmapped { address })
    }

    fn fetch16(&mut self, _ctx: &(), address: u32) -> Result<u16, BusError> {
        self.violation = true;
        Err(BusError::Unmapped { address })
    }

    /// Side-effect-free fetch of an instruction halfword: the same value the
    /// real `SystemBus::fetch16_fast` returns.
    fn fetch16_fast(&self, _ctx: &(), address: u32) -> Option<u16> {
        self.bus.read16_memory(address)
    }

    fn read_exclusive(
        &mut self,
        _ctx: &(),
        address: u32,
        _width: AccessWidth,
    ) -> Result<u32, BusError> {
        self.violation = true;
        Err(BusError::Unmapped { address })
    }

    fn write_exclusive(
        &mut self,
        _ctx: &(),
        address: u32,
        _width: AccessWidth,
        _value: u32,
    ) -> Result<bool, BusError> {
        self.violation = true;
        Err(BusError::Unmapped { address })
    }
}

/// Maximum instructions in a provable polling lap.
const POLL_LAP_MAX: u64 = 16;

/// A proven polling lap entered at CPU state `state` (see `prove_poll_lap`).
#[derive(Clone)]
struct PollLap {
    /// Instructions (= ticks) per lap.
    period: u64,
    /// Instructions from entry to the tick that performs the read.
    read_offset: u64,
    /// The read: address, width (bytes), and the value it returned.
    addr: u32,
    width: u32,
    value: u32,
    /// CPU state just before the read instruction executes.
    pre_read: CpuState,
}

/// Code fetched by a proven lap, recorded so a later window can detect
/// self-modifying code before reusing the proof.
#[derive(Clone)]
struct PollCodeLog {
    /// (pc, halfword at pc, halfword at pc + 2) per executed instruction.
    entries: [(u32, Option<u16>, Option<u16>); POLL_LAP_MAX as usize],
    len: usize,
}

impl PollCodeLog {
    fn new() -> Self {
        Self {
            entries: [(0, None, None); POLL_LAP_MAX as usize],
            len: 0,
        }
    }

    fn push(&mut self, pc: u32, bus: &SimpleBus) {
        self.entries[self.len] = (
            pc,
            bus.read16_memory(pc),
            bus.read16_memory(pc.wrapping_add(2)),
        );
        self.len += 1;
    }

    /// True when every recorded halfword still has the same value.
    fn still_matches(&self, bus: &SimpleBus) -> bool {
        self.entries[..self.len].iter().all(|&(pc, hw1, hw2)| {
            bus.read16_memory(pc) == hw1 && bus.read16_memory(pc.wrapping_add(2)) == hw2
        })
    }
}

/// One-entry memo of the most recent successful proof (performance only).
struct PollLapMemo {
    entry: CpuState,
    privileged: bool,
    negative: bool,
    /// `None` means the MPU was disabled; otherwise a clone of its state.
    mpu: Option<Mpu>,
    code: PollCodeLog,
    lap: PollLap,
}

impl PollLapMemo {
    /// Every input that could change the proof. The PIO read value is not
    /// keyed: the caller rechecks it at the first read before skipping.
    fn matches(
        &self,
        state: &CpuState,
        privileged: bool,
        negative: bool,
        mpu: &Mpu,
        bus: &SimpleBus,
    ) -> bool {
        // `privileged` is already carried by CONTROL/mode in `state`, but
        // `negative` also depends on SCS's active exception stack (NMI /
        // HardFault), which neither `state` nor `mpu` keys; keep both
        // explicit so a policy change cannot reuse a stale proof.
        if *state != self.entry || privileged != self.privileged || negative != self.negative {
            return false;
        }
        let mpu_ok = if mpu.enabled() {
            self.mpu.as_ref() == Some(mpu)
        } else {
            self.mpu.is_none()
        };
        mpu_ok && self.code.still_matches(bus)
    }
}

/// Prove that starting from `state` the instructions return to `state.pc`
/// with an identical `CpuState` after at most `POLL_LAP_MAX` instructions,
/// touching nothing but one pollable PIO read returning its current value.
/// Runs on a clone; a miss in the decode cache fails. Also returns the code
/// the lap fetched, for memo validation in later windows.
fn prove_poll_lap(
    state: &CpuState,
    cache: &mut DecodeCache,
    bus: &SimpleBus,
    periph: &Peripherals,
    mpu: &Mpu,
    privileged: bool,
    negative: bool,
) -> Option<(PollLap, PollCodeLog)> {
    let mut code = PollCodeLog::new();
    let mut sim = state.clone();
    // A disabled MPU consults no region but still applies the default
    // execute-never map; an enabled one is cloned so the proof cannot
    // change the real core's MPU.
    let mut probe_mpu = if mpu.enabled() {
        mpu.clone()
    } else {
        Mpu::default()
    };
    let mut probe = MpuCheckedBus::new(
        PollProbeBus {
            bus,
            periph,
            read: None,
            violation: false,
        },
        &mut probe_mpu,
        privileged,
        negative,
    );
    let mut pre_read = None;
    let mut read_offset = 0;
    for i in 0..POLL_LAP_MAX {
        let before = sim.clone();
        code.push(sim.pc(), bus);
        let had_read = probe.inner().read.is_some();
        let outcome = execute_one_cached_classified::<false, _, _, _>(
            &mut sim,
            &mut probe,
            &(),
            &mut CoprocPorts { rcp: None },
            cache,
            &mut DirectFetch,
            &mut FusedState::new(),
        );
        // `violation` and the mode check are defence in depth: a rejected
        // access faults the instruction today, and a lap that changes mode
        // and comes back is also caught by the final `CpuState` equality.
        // No test can tell them apart; they guard a future executor that
        // swallows a bus error. `regs_written` is required: a privileged
        // idempotent MPU-register write succeeds on the cloned MPU without
        // a fault or a `CpuState` change. `EXIT` conservatively rejects the
        // whole class (an idempotent MSR would otherwise prove).
        if outcome.is_fault()
            || probe.inner().violation
            || probe.regs_written()
            || outcome.flags().has(InsnFlags::EXIT)
            || crate::cpu::exception::is_exc_return(sim.pc())
            || sim.sev_requested
            || sim.wfe_requested
            || sim.wfi_requested
            || sim.mode() != state.mode()
        {
            return None;
        }
        if !had_read && probe.inner().read.is_some() {
            pre_read = Some(before);
            read_offset = i;
        }
        if sim.pc() == state.pc() {
            let (addr, width, value) = probe.inner().read?;
            return (sim == *state).then_some((
                PollLap {
                    period: i + 1,
                    read_offset,
                    addr,
                    width,
                    value,
                    pre_read: pre_read?,
                },
                code,
            ));
        }
    }
    None
}

impl Rp2350System {
    pub fn inject_reg_xor(
        &mut self,
        core: u8,
        reg: &str,
        xor: u32,
    ) -> Result<(), mimop::board_io::InputError> {
        use mimop::board_io::InputError;
        let mask = mimop::fault::register_xor_mask(reg, false)
            .ok_or_else(|| InputError::InvalidArgument(format!("register {reg}")))?;
        if xor == 0 || xor & !mask != 0 {
            return Err(InputError::InvalidArgument(format!("register XOR {reg}")));
        }
        let slot = match core {
            0 => &mut self.core0,
            1 => &mut self.core1,
            _ => return Err(InputError::InvalidArgument(format!("core {core}"))),
        };
        let CpuCore::Arm(cpu) = slot else {
            return Err(InputError::Unsupported("reg-xor on a RISC-V core".into()));
        };
        // Input events occur after a completed instruction, including any exception transition.
        let regs = &mut cpu.reg;
        match reg {
            "sp" => {
                let value = regs.sp() ^ xor;
                regs.set_sp(value);
            }
            "lr" => regs.r[14] ^= xor,
            "pc" => regs.r[15] ^= xor,
            "xpsr" => {
                let value = regs.xpsr() ^ xor;
                regs.restore_xpsr(value);
            }
            _ => {
                let n: usize = reg[1..]
                    .parse()
                    .map_err(|_| InputError::InvalidArgument(format!("register {reg}")))?;
                regs.r[n] ^= xor;
            }
        }
        self.poll_ff_armed = false;
        self.poll_ff_backoff = PollFfBackoff::default();
        self.poll_lap_cache = None;
        Ok(())
    }

    pub fn inject_flash_xor(
        &mut self,
        addr: u64,
        xor: u8,
    ) -> Result<(), mimop::board_io::InputError> {
        use mimop::board_io::InputError;
        if xor == 0 || addr < 0x1000_0000 || addr - 0x1000_0000 >= self.bus.xip().size() as u64 {
            return Err(InputError::InvalidArgument(format!(
                "flash XOR at {addr:#x}"
            )));
        }
        let addr = addr as u32;
        let value = self
            .bus
            .xip()
            .read8(addr)
            .ok_or_else(|| InputError::InvalidArgument(format!("flash address {addr:#x}")))?
            ^ xor;
        if !self.bus.xip_mut().debug_write8(addr, value) {
            return Err(InputError::InvalidArgument(format!(
                "flash address {addr:#x}"
            )));
        }
        self.decode_cache = DecodeCache::new();
        self.clear_block_cache();
        self.poll_ff_armed = false;
        self.poll_ff_backoff = PollFfBackoff::default();
        self.poll_lap_cache = None;
        Ok(())
    }
    pub const SRAM_FAULT_BASE: u64 = 0x2000_0000;
    pub const SRAM_FAULT_LEN: u64 = 0x8_2000;

    pub fn inject_sram_xor(
        &mut self,
        addr: u64,
        xor: u8,
    ) -> Result<(), mimop::board_io::InputError> {
        use mimop::board_io::InputError;
        let addr = u32::try_from(addr)
            .map_err(|_| InputError::InvalidArgument(format!("SRAM address {addr:#x}")))?;
        if !(Self::SRAM_FAULT_BASE..Self::SRAM_FAULT_BASE + Self::SRAM_FAULT_LEN)
            .contains(&u64::from(addr))
            || xor == 0
        {
            return Err(InputError::InvalidArgument(format!(
                "SRAM XOR at {addr:#x}"
            )));
        }
        let value = self
            .bus
            .sram()
            .read8(addr)
            .ok_or_else(|| InputError::InvalidArgument(format!("SRAM address {addr:#x}")))?
            ^ xor;
        if !self.bus.sram_mut().write8(addr, value) {
            return Err(InputError::InvalidArgument(format!(
                "SRAM address {addr:#x}"
            )));
        }
        self.decode_cache = DecodeCache::new();
        self.clear_block_cache();
        self.poll_ff_armed = false;
        self.poll_ff_backoff = PollFfBackoff::default();
        self.poll_lap_cache = None;
        Ok(())
    }
    /// Apply the host input word before the next instruction or PIO sample.
    pub fn set_external_gpio_input(&mut self, levels: u64) {
        self.set_gpio_drive((1 << 48) - 1, levels);
    }
    pub fn set_gpio_drive(&mut self, mask: u64, levels: u64) {
        let previous = banks(
            gpio_pin_level_lo_of(&self.resolved_gpio),
            gpio_pin_level_lo_of(&self.resolved_gpio_hi),
        );
        self.periph
            .io_bank0
            .pads
            .external(mask & ((1 << 48) - 1), levels);
        let levels = self.periph.io_bank0.pads.floating(previous);
        let hi = self.bank1_input();
        self.periph
            .sysctrl
            .syscfg
            .inputs
            .edge(self.current_tick.0, hi | previous, hi | levels);
        self.periph.sio.set_host_input(levels);
        self.periph
            .record_pio_inputs(self.current_tick.0.saturating_add(1));
        self.periph.refresh_pio_config();
        let time = self.time().0;
        let p = &mut self.periph.sysctrl.rom.powman;
        p.advance(time);
        p.sample(levels);
        self.periph.refresh_irq_poll();
        self.resolved_gpio.set_input(levels as u32);
        self.resolved_gpio_hi.set_input((levels >> 32) as u32);
        if self.periph.io_bank0.irq_enabled() {
            self.sample_gpio_irq();
        }
        self.periph.sample_modem(self.current_tick.0);
        self.sync_spi_pads();
        self.sample_strips();
        if self.periph.i2c_bus.wired() {
            self.periph.sync_i2c(self.current_tick.0);
        }
        self.periph.sample_usb_power();
        if self.periph.sysctrl.usb.irq {
            self.periph.refresh_irq_poll();
        }
    }
    #[inline]
    pub fn new() -> Self {
        Self::with_arch(ArchSel::default())
    }

    #[inline]
    pub fn with_arch(arch: ArchSel) -> Self {
        let resolved = crate::errata::REGISTRY
            .configure(&crate::errata::ErrataConfig::new(
                crate::errata::REGISTRY.default,
            ))
            .expect("default RP2350 errata");
        Self::with_resolved(arch, resolved).expect("default RP2350 errata")
    }

    pub fn with_errata(
        config: crate::errata::ErrataConfig,
    ) -> Result<Self, crate::errata::ErrataError> {
        Self::with_arch_and_errata(ArchSel::default(), config)
    }

    pub fn with_arch_and_errata(
        arch: ArchSel,
        config: crate::errata::ErrataConfig,
    ) -> Result<Self, crate::errata::ErrataError> {
        Self::with_resolved(arch, crate::errata::REGISTRY.configure(&config)?)
    }
    pub(crate) fn with_resolved(
        arch: ArchSel,
        resolved: mimop::errata::ResolvedErrata,
    ) -> Result<Self, mimop::errata::ErrataError> {
        let (variant, errata) = resolved.for_registry(&crate::errata::REGISTRY)?;
        Ok(Self::from_resolved(arch, variant, errata))
    }

    // Construct directly in the caller's storage after resolving fallible options.
    fn from_resolved(
        arch: ArchSel,
        variant: crate::errata::ChipVariant,
        errata: crate::errata::ErrataSet,
    ) -> Self {
        let core0 = match arch.core0 {
            Arch::Arm => CpuCore::Arm(crate::cpu::CpuState::default()),
            Arch::RiscV => riscv::core(0, &errata),
        };
        let core1 = match arch.core1 {
            Arch::Arm => CpuCore::Arm(crate::cpu::CpuState::default()),
            Arch::RiscV => riscv::core(1, &errata),
        };
        let mut bus = SimpleBus::with_map(&RP2350_MEMORY_MAP);
        bootrom::install_variant(&mut bus, variant);
        let mut periph_sysctrl = SysCtrl::default();
        periph_sysctrl.rom.image_handoff();
        periph_sysctrl.clocks = crate::sysctrl::Clocks::for_variant(variant);
        let randomised = variant.revision != "A2";
        periph_sysctrl.rom.rosc.set_randomised(randomised, 0);
        let gpios = if variant.package == "QFN80" { 48 } else { 30 };
        periph_sysctrl.rom.otp.set_stepping(variant.revision);
        periph_sysctrl.rom.otp.preload_info(gpios);
        periph_sysctrl.rom.otp.start_as(arch.bits());
        periph_sysctrl.sysinfo = crate::sysctrl::Sysinfo::new(variant);
        Self {
            lenient_mmio: None,
            variant,
            errata,
            e19_watchdog_hang: errata.has(crate::errata::RP2350_E19),
            core0,
            core1,
            bus,
            periph: Peripherals {
                apb_active: false,
                e28: errata.has(crate::errata::RP2350_E28),
                e17: errata.has(crate::errata::RP2350_E17),
                e3: errata.has(crate::errata::RP2350_E3),
                irq_poll: u64::MAX,
                window_due: u64::MAX,
                apb_pads_dirty: false,
                sysctrl: periph_sysctrl,
                qmi: Some({
                    let mut q = crate::qmi::Qmi::with_flash(
                        mimop::components::spi_nor::FlashChip::winbond(RP2350_MEMORY_MAP.xip_size),
                    );
                    q.e11 = errata.has(crate::errata::RP2350_E11);
                    q
                }),
                sio: Sio::with_errata(errata),
                io_bank0: {
                    let mut io = IoBank0::new(IO_BANK0_BASE, GPIO_COUNT);
                    io.pads = mimop_rp_common::pads::PadBank::rp2350();
                    io.pads.e9 = errata.has(crate::errata::RP2350_E9);
                    io
                },
                uart0: Uart::with_sys_clk_hz(crate::timer::SYS_CLK_HZ).with_tx_wire_enabled(),
                uart1: Uart::with_sys_clk_hz(crate::timer::SYS_CLK_HZ).with_tx_wire_enabled(),
                spi_bus: Default::default(),
                spi0: Spi::new(),
                spi1: Spi::new(),
                i2c0: I2c::new(),
                i2c1: I2c::new(),
                i2c_bus: Default::default(),
                strips: Default::default(),
                adc: Adc::with_layout(match variant.package {
                    "QFN80" => AdcLayout::RP2350B,
                    _ => AdcLayout::RP2350A,
                }),
                pwm: Pwm::with_layout(PwmLayout::RP2350),
                timer0: Timer::new(),
                timer1: Timer::new(),
                pio0: PioBlock::new(),
                pio1: PioBlock::new(),
                pio2: PioBlock::new(),
                pio_config: Default::default(),
                pio_inputs: Default::default(),
                hstx: Hstx::new(),
                quiet_pwm: (0, 0),
            },
            dma: DmaControllerN::new().with_errata(
                errata.has(crate::errata::RP2350_E5),
                errata.has(crate::errata::RP2350_E8),
            ),
            nvic0: Nvic::new(),
            nvic1: Nvic::new(),
            scs0: Scs::new(),
            scs1: Scs::new(),
            mpu0: Mpu::new(),
            mpu1: Mpu::new(),
            fault_policy: FaultPolicy::default(),
            lockup: None,
            core1_running: false,
            wfe_sleeping: [false; 2],
            wfi_sleeping: [false; 2],
            irq_lines: [0; 2],
            boot_protocol: Core1BootProtocol::new(),
            boot_mode: bootrom::BootMode::DirectElf,
            image_loaded: false,
            boot_target: None,
            rcp: Rcp {
                cores: [Default::default(), arch.secondary_rcp()],
                ..Default::default()
            },
            global_monitor: GlobalMonitor::new(),
            decode_cache: DecodeCache::new(),
            block_cache: BlockCache::default(),
            chain_probes: [ChainProbe::INITIAL; 2],
            quantum: Default::default(),
            dma_blocked_write: None,
            resolved_gpio: GpioState::new(),
            resolved_gpio_hi: GpioState::new(),
            gpio_dirty: false,
            batch_break: false,
            batched_ticks: 0,
            batch_windows: 0,
            fused_ticks: 0,
            block_ticks: 0,
            asleep_skipped_ticks: 0,
            quiet_loop_entries: 0,
            poll_ff_ticks: 0,
            poll_ff_armed: false,
            poll_ff_backoff: PollFfBackoff::default(),
            poll_lap_cache: None,
            fused_dual_ticks: 0,
            batch_exits: 0,
            current_tick: Tick::ZERO,
            halted: false,
            halt_reason: None,
            profile: ProfileCounters::new(),
        }
    }

    /// The silicon stepping and package selected at construction.
    pub fn variant(&self) -> crate::errata::ChipVariant {
        self.variant
    }
    /// The resolved errata set used by this system.
    pub fn errata(&self) -> &crate::errata::ErrataSet {
        &self.errata
    }
    /// Reconstructs the selected variant and effective errata overrides.
    pub fn errata_config(&self) -> crate::errata::ErrataConfig {
        self.errata.config(self.variant, crate::errata::ERRATA)
    }

    /// The architecture selection this system was constructed with.
    pub fn arch_sel(&self) -> ArchSel {
        let of = |core: &CpuCore| match core {
            CpuCore::Arm(_) => Arch::Arm,
            CpuCore::RiscV(_) => Arch::RiscV,
        };
        ArchSel {
            core0: of(&self.core0),
            core1: of(&self.core1),
        }
    }

    /// Register fault capabilities for cores that support ARM register XOR injection.
    pub fn fault_register_capabilities(&self) -> Vec<(u8, Vec<String>)> {
        let arch = self.arch_sel();
        [(0, arch.core0), (1, arch.core1)]
            .into_iter()
            .filter(|(_, selected)| *selected == Arch::Arm)
            .map(|(core, _)| (core, mimop::fault::arm_register_names()))
            .collect()
    }

    /// Cycles of the clk_sys that the firmware selected. See [`Self::time`].
    pub fn current_tick(&self) -> Tick {
        self.current_tick
    }

    /// Time in periods of the nominal clk_sys.
    #[inline]
    pub fn time(&self) -> Tick {
        Tick(self.periph.sysctrl.sys_clock.time(self.current_tick.0))
    }

    /// Hands the tick generators of SysTick to the cores.
    fn sync_systick(&mut self) {
        let ticks = &self.periph.sysctrl.ticks;
        for (core, scs) in [&mut self.scs0, &mut self.scs1].into_iter().enumerate() {
            scs.for_each_systick(|systick| systick.set_generator(ticks.generator(core)));
        }
        self.periph.sysctrl.rom.systick_synced();
    }

    /// The clock registers, the oscillators or the PLLs changed.
    pub(crate) fn refresh_clocks(&mut self) {
        self.periph.refresh_sys_clock(self.current_tick.0);
        self.sync_systick();
    }

    /// Queue a byte on UART `index`'s RX wire, paced at the firmware-
    /// programmed baud rate (WF-E). See [`BoardInput::push_uart_rx_paced`].
    ///
    /// [`BoardInput::push_uart_rx_paced`]: mimop::board::BoardInput::push_uart_rx_paced
    pub fn push_uart_rx_paced(&mut self, index: u8, byte: u8) -> UartRxAccept {
        if self.uart_stopped(index) {
            return UartRxAccept::ReceiverDisabled;
        }
        self.periph.refresh_uart_clock_if_due(self.current_tick.0);
        let now = self.time().0;
        let uart = match index {
            0 => &mut self.periph.uart0,
            1 => &mut self.periph.uart1,
            _ => return UartRxAccept::UnknownPort,
        };
        uart_enqueue_to_accept(uart.enqueue_rx_paced(byte, now))
    }

    pub fn push_uart_rx_paced_error(
        &mut self,
        index: u8,
        byte: u8,
        error: mimop::fault::UartLineError,
    ) -> UartRxAccept {
        if self.uart_stopped(index) {
            return UartRxAccept::ReceiverDisabled;
        }
        if error == mimop::fault::UartLineError::Noise {
            return UartRxAccept::UnsupportedError;
        }
        self.periph.refresh_uart_clock_if_due(self.current_tick.0);
        let now = self.time().0;
        let uart = match index {
            0 => &mut self.periph.uart0,
            1 => &mut self.periph.uart1,
            _ => return UartRxAccept::UnknownPort,
        };
        uart_enqueue_to_accept(uart.enqueue_rx_paced_error(byte, error, now))
    }

    /// Pin UART `index`'s paced RX arrival rate to `baud`, ignoring the
    /// firmware-programmed divisors (`None` restores register-derived
    /// pacing). Intended for fixtures and replay.
    pub fn set_uart_rx_baud_override(&mut self, index: u8, baud: Option<u32>) {
        match index {
            0 => self.periph.uart0.set_rx_baud_override(baud),
            1 => self.periph.uart1.set_rx_baud_override(baud),
            _ => {}
        }
    }

    pub fn is_halted(&self) -> bool {
        self.halted
    }

    pub(crate) fn uart_stopped(&self, index: u8) -> bool {
        index < 2
            && (self.is_dormant()
                || self.periph.sysctrl.clocks.off & (gate::UART0 << (index * 2)) != 0)
    }
    pub fn sleep_deadline(&self) -> Option<u64> {
        use mimop_rp_common::Dormant;
        let p = &self.periph.sysctrl.rom.powman;
        let deadline = self.periph.sysctrl.sys_clock.tick(p.deadline());
        match self.periph.sysctrl.xosc.power {
            Dormant::Running => None,
            Dormant::Starting(t) => Some(t),
            Dormant::ClockLost(t) => Some(t.min(deadline)),
            Dormant::PowerDown if p.wake() != 0 => None,
            Dormant::PowerDown => Some(deadline),
            _ if self.periph.io_bank0.pending_pins(2) == 0
                && self.periph.sysctrl.io_qspi.pins.bank.pending_pins(2) == 0
                && !p.alarm_wake() =>
            {
                Some(deadline)
            }
            _ => None,
        }
    }
    pub fn is_dormant(&self) -> bool {
        self.periph.sysctrl.xosc.power != mimop_rp_common::Dormant::Running
    }
    #[cold]
    #[inline(never)]
    fn step_dormant(&mut self) -> bool {
        self.wait_dormant(Tick(self.current_tick.0.saturating_add(1)))
    }
    #[cold]
    #[inline(never)]
    fn wait_dormant(&mut self, limit: Tick) -> bool {
        if self.periph.sysctrl.rom.powman.powered_down() {
            self.wait_power(limit);
            return true;
        }
        use mimop_rp_common::Dormant;
        let now = self.current_tick.0;
        let time = self.time().0;
        let alarm = self.periph.sysctrl.rom.powman.deadline();
        let alarm = self.periph.sysctrl.sys_clock.tick(alarm);
        let mut end = limit.0.min(alarm);
        if let Dormant::ClockLost(next) = self.periph.sysctrl.xosc.power {
            if next <= now {
                self.periph.sysctrl.clocks.resus.expire(time);
                self.refresh_clocks();
                return false;
            }
            end = end.min(next);
        }
        if self.periph.sysctrl.xosc.power.waiting() {
            self.sample_gpio_irq();
            if self.periph.io_bank0.pending_pins(2) != 0
                || self.periph.sysctrl.rom.powman.alarm_wake()
                || self.periph.sysctrl.io_qspi.pins.bank.pending_pins(2) != 0
            {
                let ready = if self.periph.sysctrl.xosc.power == Dormant::Xosc {
                    self.periph.sysctrl.xosc.write(
                        8,
                        0x77616b65,
                        mimop_rp_common::write_kind::WriteKind::Normal,
                        time,
                    );
                    self.periph.sysctrl.xosc.stable_at().unwrap_or(time + 1)
                } else {
                    time + self.periph.sysctrl.rom.rosc.wake()
                };
                let ready = self.periph.sysctrl.sys_clock.tick(ready);
                self.periph.sysctrl.xosc.power = Dormant::Starting(ready);
            }
        }
        if let Dormant::Starting(ready) = self.periph.sysctrl.xosc.power {
            end = end.min(ready);
        }
        let n = end - now;
        self.scs0.defer_cycles(n);
        self.scs1.defer_cycles(n);
        self.scs0.for_each_systick(|systick| systick.defer(now, n));
        self.scs1.for_each_systick(|systick| systick.defer(now, n));
        let p = &mut self.periph;
        let span = p.sysctrl.sys_clock.span(now, n);
        p.timer0.defer(now, n, true, true);
        p.timer1.defer(now, n, true, true);
        p.sysctrl.usb.defer(span);
        p.sysctrl.rom.rosc.defer(time, span);
        p.adc.defer(span);
        p.uart0.defer(time, span);
        p.uart1.defer(time, span);
        p.pio0.defer(n);
        p.pio1.defer(n);
        p.pio2.defer(n);
        self.periph.sysctrl.watchdog.defer(now, n, true, true);
        self.periph.sysctrl.ticks.defer(now, n);
        self.periph.sio.interrupts.defer_reference(now, n);
        self.periph.spi0.defer(span);
        self.periph.spi1.defer(span);
        self.periph.i2c_bus.defer(n);
        self.current_tick = Tick(end);
        if end >= alarm {
            let time = self.time().0;
            self.periph.sysctrl.rom.powman.advance(time);
            self.periph.refresh_irq_poll();
        }
        if self.periph.sysctrl.xosc.power == Dormant::Starting(end) {
            self.periph.sysctrl.xosc.power = Dormant::Running;
            self.periph.schedule_usb(end);
        }

        n != 0
    }
    fn clock_lost(&self) -> bool {
        self.periph.sysctrl.xosc.power == mimop_rp_common::Dormant::ClockLost(u64::MAX)
    }
    fn waiting_external(&self) -> bool {
        let p = &self.periph.sysctrl.rom.powman;
        if self.periph.sysctrl.xosc.power.held() {
            return true;
        }
        if p.powered_down() {
            return p.wake() == 0 && p.deadline() == u64::MAX;
        }
        if p.deadline() != u64::MAX {
            return false;
        }
        if self.clock_lost() {
            return true;
        }
        if p.alarm_wake() {
            return false;
        }
        self.periph.sysctrl.xosc.power.waiting()
            && self.periph.io_bank0.pending_pins(2) == 0
            && self.periph.sysctrl.io_qspi.pins.bank.pending_pins(2) == 0
    }
    pub fn halt_reason(&self) -> Option<&str> {
        self.halt_reason.as_deref().or_else(|| {
            self.waiting_external()
                .then_some(if self.periph.sysctrl.rom.powman.powered_down() {
                    "POWMAN P1 waiting for external input"
                } else if self.periph.sysctrl.xosc.power.held() {
                    mimop_rp_common::Dormant::HELD
                } else if self.clock_lost() {
                    mimop_rp_common::Dormant::CLOCK_LOST
                } else {
                    mimop_rp_common::Dormant::EXTERNAL_WAIT
                })
        })
    }

    /// Structured lockup reason, if the system halted because a core
    /// locked up (see [`crate::sysexc::Lockup`]).
    pub fn lockup(&self) -> Option<&Lockup> {
        self.lockup.as_ref()
    }

    /// Board-level [`mimop::board::LockupReport`] of [`Self::lockup`]:
    /// the cause plus the locked-up core's CFSR / HFSR and, when their
    /// VALID bits are set, BFAR / MMFAR.
    pub fn lockup_report(&self) -> Option<mimop::board::LockupReport> {
        use crate::scs::cfsr;
        let lockup = self.lockup.as_ref()?;
        let scs = if lockup.core == 0 {
            &self.scs0
        } else {
            &self.scs1
        };
        let active_name = match crate::sysexc::Exception::from_number(lockup.active_exception) {
            None => "Thread mode".to_string(),
            Some(crate::sysexc::Exception::Irq(n)) => format!("IRQ{n}"),
            Some(e) => e.name().to_string(),
        };
        Some(mimop::board::LockupReport {
            core: lockup.core,
            cause: lockup.cause.to_string(),
            active_exception: lockup.active_exception,
            active_name,
            pc: lockup.pc,
            cfsr: scs.cfsr(),
            hfsr: scs.hfsr(),
            bfar: (scs.cfsr() & cfsr::BFARVALID != 0).then(|| scs.bfar()),
            mmfar: (scs.cfsr() & cfsr::MMARVALID != 0).then(|| scs.mmfar()),
        })
    }

    pub fn fault_policy(&self) -> FaultPolicy {
        self.fault_policy
    }

    pub fn set_fault_policy(&mut self, policy: FaultPolicy) {
        self.fault_policy = policy;
    }

    pub fn set_mmio_policy(&mut self, policy: MmioPolicy) {
        match policy {
            MmioPolicy::Strict => self.lenient_mmio = None,
            MmioPolicy::Lenient if self.lenient_mmio.is_none() => {
                self.lenient_mmio = Some(Box::new(LenientMmio::with_reset_values(
                    crate::lenient_reset_values::RESET_VALUES,
                )));
            }
            MmioPolicy::Lenient => {}
        }
    }

    pub fn mmio_policy(&self) -> MmioPolicy {
        if self.lenient_mmio.is_some() {
            MmioPolicy::Lenient
        } else {
            MmioPolicy::Strict
        }
    }

    pub fn lenient_mmio_warning_count(&self) -> usize {
        self.lenient_mmio
            .as_deref()
            .map_or(0, |mmio| mmio.warnings().len())
    }

    pub fn lenient_mmio_warnings_from(&self, start: usize) -> Vec<String> {
        self.lenient_mmio.as_deref().map_or_else(Vec::new, |mmio| {
            mmio.warnings()
                .get(start..)
                .unwrap_or_default()
                .iter()
                .map(ToString::to_string)
                .collect()
        })
    }

    pub fn lenient_mmio_warnings(&self) -> Vec<String> {
        self.lenient_mmio
            .as_deref()
            .map_or_else(Vec::new, LenientMmio::warning_lines)
    }

    /// Solders an erased flash of this type to the QMI bus.
    pub fn set_flash(&mut self, chip: mimop::components::spi_nor::FlashChip) {
        if self.flash_chip() == chip {
            return;
        }
        let Some(qmi) = &mut self.periph.qmi else {
            return;
        };
        let mut array =
            mimop_rp_common::memory::FlatMemory::new(RP2350_MEMORY_MAP.xip_base, chip.bytes, true);
        if matches!(self.boot_mode, bootrom::BootMode::RomFlash(_)) {
            array.as_mut_slice().fill(0xff);
        }
        *self.bus.flash_array_mut() = array;
        qmi.set_flash(&mut self.bus, chip);
        self.clear_block_cache();
    }
    pub fn flash_chip(&self) -> mimop::components::spi_nor::FlashChip {
        self.periph.qmi.as_ref().map_or(
            mimop::components::spi_nor::FlashChip::winbond(RP2350_MEMORY_MAP.xip_size),
            |qmi| qmi.flash_chip(),
        )
    }

    /// Reset emulated hardware before a board reload. The cable, serial
    /// queues and host configuration survive the change of firmware.
    pub fn reset_for_load(&mut self) -> Result<(), String> {
        let mut next = Self::with_arch_and_errata(self.arch_sel(), self.errata_config())
            .expect("preserved RP2350 errata");
        next.fix_sys_clock(self.periph.sysctrl.sys_clock.fixed());
        next.set_flash(self.flash_chip());
        next.set_boot_mode(self.boot_mode().clone())?;
        next.set_fault_policy(self.fault_policy());
        next.set_mmio_policy(self.mmio_policy());
        if let (Some(dst), Some(src)) = (&mut next.periph.qmi, &mut self.periph.qmi) {
            dst.inherit_psram(src);
        }
        next.periph.spi_bus = std::mem::take(&mut self.periph.spi_bus);
        let now = self.time().0;
        next.periph.strips = std::mem::take(&mut self.periph.strips);
        next.periph.strips.rebase(now);
        next.periph
            .i2c_bus
            .inherit_targets(&mut self.periph.i2c_bus);
        next.periph.sysctrl.usb = std::mem::take(&mut self.periph.sysctrl.usb);
        next.periph.sysctrl.usb.reset();
        next.periph.schedule_usb(0);
        let power = self.periph.sysctrl.xosc.power;
        if power.held() {
            next.periph.sysctrl.xosc.power = power;
        }
        *self = next;
        Ok(())
    }

    /// Load an ELF and perform the Cortex-M reset sequence on core0.
    ///
    /// Bare-metal ELFs keep the rp-common DirectElf rule (vector table at
    /// the lowest loaded PT_LOAD address). A RP2350 flash image with a
    /// bootable `IMAGE_DEF` instead takes the boot ROM's PC/SP/VTOR from
    /// its metadata — notably not from ELF `e_entry`, which pico-sdk uses
    /// to re-enter the boot ROM. See [`crate::image_def`].
    pub fn load_elf(&mut self, elf_data: &[u8]) -> Result<ElfLoadResult, ElfError> {
        self.clear_block_cache();
        if matches!(self.boot_mode, bootrom::BootMode::RomFlash(_)) {
            let result = crate::flash_elf::load_flash_elf(&mut self.bus, elf_data)?;
            self.image_loaded = true;
            if let Some(store) = &mut self.lenient_mmio {
                store.clear_all();
            }
            return Ok(result);
        }
        let riscv = riscv::machine(elf_data)? == Arch::RiscV;
        image_def::check_direct_boot(elf_data, self.bus.xip().size(), riscv, self.errata)?;
        if riscv {
            return self.load_riscv(elf_data);
        }
        let mut result = mimop_rp_common::elf::load_elf(&mut self.bus, elf_data)?;
        if self.arch_sel() != ArchSel::default() {
            self.core0 = CpuCore::Arm(Default::default());
            self.core1 = CpuCore::Arm(Default::default());
            self.core1_running = false;
        }
        self.periph.sysctrl.rom.otp.start_as(0);
        self.image_loaded = true;
        if let Some(store) = &mut self.lenient_mmio {
            store.clear_all();
        }
        let image_target = image_def::boot_target_in_elf(elf_data, self.bus.xip().size());
        let mut msplim = None;
        if let Some(target) = image_target {
            // SDK flash helpers copy the XIP re-entry routine from BOOTRAM.
            self.periph
                .sysctrl
                .bootram
                .write(0, 0x4770, WriteKind::Normal); // bx lr
            result.entry_point = target.pc;
            result.initial_sp = target.sp;
            result.vtor = target.vtor;
            msplim = target.msplim;
        }
        self.scs0.write(0xD08, result.vtor);
        self.boot_target = Some(image_def::BootTarget {
            pc: result.entry_point,
            sp: result.initial_sp,
            vtor: result.vtor,
            msplim,
            arch: Arch::Arm,
        });
        let CpuCore::Arm(state) = &mut self.core0 else {
            unreachable!()
        };
        state.reg.set_pc(result.entry_point);
        state.reg.set_sp_main(result.initial_sp);
        // Do not inherit a stack limit from a previous image.
        state.reg.msplim = msplim.unwrap_or(0);
        Ok(result)
    }

    pub fn boot_mode(&self) -> &bootrom::BootMode {
        &self.boot_mode
    }

    fn bank1_input(&self) -> u64 {
        u64::from(
            self.periph
                .sysctrl
                .io_qspi
                .pins
                .inputs(self.periph.qspi_source()),
        ) << 56
    }

    fn sample_bank1(&mut self, previous: u64) {
        let lo = banks(
            gpio_pin_level_lo_of(&self.resolved_gpio),
            gpio_pin_level_lo_of(&self.resolved_gpio_hi),
        ) & ((1 << 48) - 1);
        let now = self.bank1_input();
        self.periph
            .sysctrl
            .syscfg
            .inputs
            .edge(self.current_tick.0, lo | previous, lo | now);
    }

    pub fn bootsel(&self) -> bool {
        self.periph.sysctrl.rom.bootsel
    }

    /// Set the external BOOTSEL button before stepping the ROM.
    pub fn set_bootsel(&mut self, pressed: bool) {
        let old = self.bank1_input();
        self.periph.sysctrl.rom.bootsel = pressed;
        self.periph.settle_qspi();
        self.sample_bank1(old);
    }

    pub fn set_boot_mode(&mut self, mode: bootrom::BootMode) -> Result<(), String> {
        if self.image_loaded {
            return Err("boot mode must be selected before loading an image".into());
        }
        if matches!(self.boot_mode, bootrom::BootMode::RomFlash(_))
            && matches!(mode, bootrom::BootMode::DirectElf)
        {
            return Err("a system with a mapped boot ROM must be recreated for DirectElf".into());
        }
        if let bootrom::BootMode::RomFlash(rom) = &mode {
            for index in [crate::errata::RP2350_E13, crate::errata::RP2350_E22] {
                let entry = &crate::errata::ERRATA[index.0 as usize];
                if self.errata.has(index) != entry.applies_to(self.variant) {
                    return Err(format!("{} cannot override the mask ROM image", entry.id));
                }
            }
            let selected = crate::errata::Stepping::from(self.variant).bootrom_version();
            if rom.version() != selected {
                let name = |v| match v {
                    2 => "A2",
                    3 => "A3",
                    4 => "A4",
                    _ => "unknown",
                };
                return Err(format!(
                    "boot ROM version {} ({}) differs from selected RP2350 revision {} (ROM version {}); use --revision",
                    rom.version(),
                    name(rom.version()),
                    name(selected),
                    selected
                ));
            }
        }
        if let bootrom::BootMode::RomFlash(rom) = &mode {
            self.bus.rom_mut().load(0, rom.bytes());
            self.periph.sysctrl.rom.start_rom_boot();
            self.periph
                .sysctrl
                .leniency
                .record(Leniency::XipCacheUnmodelled);
            let mut controller = crate::qmi::Qmi::with_flash(self.flash_chip());
            controller.e11 = self.errata.has(crate::errata::RP2350_E11);
            if let Some(old) = &mut self.periph.qmi {
                controller.inherit_psram(old);
            }
            self.periph.qmi = Some(controller);
            let size = self.bus.xip().size();
            self.bus.xip_mut().load(0x1000_0000, &vec![0xff; size]);
            self.boot_target = None;
            for core in 0..2 {
                self.connect_core(core);
            }
            self.reset_rom_cores(rom);
            self.periph.start_clocks_from_reset(self.current_tick.0);
            self.sync_systick();
        }
        self.boot_mode = mode;
        Ok(())
    }

    fn reset_rom_cores(&mut self, rom: &bootrom::BootRom) {
        for (core, nvic, mpu, scs) in [
            (
                &mut self.core0,
                &mut self.nvic0,
                &mut self.mpu0,
                &mut self.scs0,
            ),
            (
                &mut self.core1,
                &mut self.nvic1,
                &mut self.mpu1,
                &mut self.scs1,
            ),
        ] {
            if let CpuCore::Arm(state) = core {
                *state = CpuState::default();
                state.reg.set_sp_main(rom.initial_sp_word() & !3);
                state.reg.set_pc(rom.reset_pc());
            }
            *nvic = Nvic::new();
            *mpu = Mpu::new();
            *scs = Scs::new();
        }
        self.core1_running = true;
        self.wfe_sleeping = [false; 2];
        self.wfi_sleeping = [false; 2];
        self.halted = false;
        self.halt_reason = None;
        self.lockup = None;
        self.decode_cache = DecodeCache::new();
        self.clear_block_cache();
        self.global_monitor = GlobalMonitor::new();
        self.rcp = Rcp::default();
        self.rcp.cores[1] = self.arch_sel().secondary_rcp();
        self.poll_ff_armed = false;
        self.poll_ff_backoff = PollFfBackoff::default();
        self.poll_lap_cache = None;
    }

    fn apply_proc1_psm_transition(&mut self, held: bool) {
        // §7.4.2: FRCE_OFF holds PROC1 regardless of the boot source.
        if held {
            self.core1_running = false;
        } else if !self.periph.sysctrl.rom.rom_boot {
            // §5.3: DirectElf emulates the ROM FIFO listener after release.
            self.apply_reset_domains(1 << 24, 0);
        } else {
            self.connect_core(1);
            // §3.6.3.1. A RISC-V core 0 cannot write the salt that an Arm core 1 waits for.
            self.rcp.cores[1].salt_valid |= self.arch_sel().secondary_rcp().salt_valid;
            let bootrom::BootMode::RomFlash(rom) = &self.boot_mode else {
                unreachable!()
            };
            if let CpuCore::RiscV(_) = &self.core1 {
                self.core1 = riscv::core(1, &self.errata);
            } else if let CpuCore::Arm(state) = &mut self.core1 {
                let observe = state.observe.take();
                *state = CpuState::default();
                state.observe = observe;
                state.reg.set_sp_main(rom.initial_sp_word() & !3);
                state.reg.set_pc(rom.reset_pc());
            }
            self.nvic1 = Nvic::new();
            self.mpu1 = Mpu::new();
            self.scs1 = Scs::new();
            self.global_monitor.take_event(1);
            self.wfe_sleeping[1] = false;
            self.wfi_sleeping[1] = false;
            self.core1_running = true;
        }
    }

    fn clear_block_cache(&mut self) {
        self.block_cache.clear();
        self.chain_probes = [ChainProbe::INITIAL; 2];
        self.quantum = Default::default();
        self.dma_blocked_write = None;
    }

    pub fn debug_reset(&mut self) {
        if let CpuCore::RiscV(h) = &self.core0 {
            let pc = h.pc();
            self.halt_riscv(0, pc, "debug reset unsupported");
            return;
        }
        if let bootrom::BootMode::RomFlash(rom) = self.boot_mode.clone() {
            self.reset_rom_cores(&rom);
        } else {
            self.clear_block_cache();
        }
    }

    pub fn load_flash_bytes(&mut self, address: u32, data: &[u8]) -> Result<(), String> {
        let offset = address
            .checked_sub(0x1000_0000)
            .ok_or("flash load outside RP2350 XIP array")? as usize;
        if offset
            .checked_add(data.len())
            .is_none_or(|end| end > self.bus.xip().size())
        {
            return Err("flash load outside RP2350 XIP array".into());
        }
        self.bus.xip_mut().load(address, data);
        self.clear_block_cache();
        self.image_loaded = true;
        Ok(())
    }

    /// Test support for an unsigned Secure Arm image at flash start, at the
    /// point where the real mask ROM transfers control to its vector table.
    #[doc(hidden)]
    pub fn start_rom_flash_app_for_test(&mut self) -> Result<(), String> {
        if !matches!(self.boot_mode, bootrom::BootMode::RomFlash(_)) {
            return Err("RomFlash mode required".into());
        }
        let target = image_def::boot_target(self.bus.xip().as_slice())
            .ok_or("flash has no bootable Secure Arm IMAGE_DEF")?;
        if target.vtor != 0x1000_0000 {
            return Err("test handoff requires a vector table at flash start".into());
        }
        let qmi = self.periph.qmi.as_mut().ok_or("RomFlash QMI missing")?;
        let storage = self.bus.xip_mut().as_mut_slice();
        // Datasheet table 463: EBh comes first and fails when QE is clear, and then BBh.
        // A2/A3/A4 handoff leaves both M0/M1 on that read with a command prefix; the NOR
        // is outside continuous-read mode.
        let (format, command) = if qmi.flash.quad_enabled() {
            (0x0004_92a8, 0xeb)
        } else {
            (0x9154, 0xbb)
        };
        for (offset, value) in [
            (0, 0x00c1_0800),
            (0x0c, 0x6000_7203),
            (0x10, format),
            (0x14, command),
            (0x18, 0x1000),
            (0x1c, 0xa002),
            (0x20, 0x6000_7203),
            (0x24, format),
            (0x28, command),
            (0x2c, 0x1000),
            (0x30, 0xa002),
        ] {
            qmi.write(offset, value, storage);
        }
        let CpuCore::Arm(core) = &mut self.core0 else {
            return Err("Secure Arm image requires an Arm core".into());
        };
        core.reg.set_pc(target.pc);
        core.reg.set_sp_main(target.sp);
        self.scs0.write(0xd08, target.vtor);
        self.boot_target = Some(target);
        self.periph.sysctrl.rom.image_handoff();
        // Synthetic ROM has no SIO FIFO launch loop; keep core 1 parked for
        // single-core firmware rather than executing its reset spin forever.
        self.core1_running = false;
        self.wfe_sleeping[1] = true;
        Ok(())
    }

    /// Report model leniencies used while running this system.
    pub fn leniencies(&self) -> Vec<Leniency> {
        let mut bits = self.periph.sysctrl.leniency;
        if self.periph.adc.debug_read(0) & 1 != 0
            && self.periph.sysctrl.clk_adc_hz(self.current_tick.0) != Some(48_000_000)
        {
            bits.record(Leniency::AdcFixedClock);
        }
        if (0..16).any(|channel| {
            let state = self.dma.channel_snapshot(channel);
            state.busy && (state.ctrl >> 17) & 0x3f == 53 && !self.periph.sysctrl.rom.trace.dreq()
        }) {
            bits.record(Leniency::CoreSightDreq);
        }
        if self
            .periph
            .sysctrl
            .clk_peri_hz(self.current_tick.0)
            .is_none()
            && (self.periph.uart0.is_enabled() || self.periph.uart1.is_enabled())
        {
            bits.record(Leniency::UartFallbackClock);
        }
        if self.periph.uart0.host_drain_bypassed_wire()
            || self.periph.uart1.host_drain_bypassed_wire()
        {
            bits.record(Leniency::HostDrainBypassedWire);
        }
        if self
            .periph
            .sysctrl
            .pll_sys
            .locked(self.periph.sysctrl.xosc.stable(self.time().0))
            || self
                .periph
                .sysctrl
                .pll_usb
                .locked(self.periph.sysctrl.xosc.stable(self.time().0))
        {
            bits.record(Leniency::PllInstantLock);
        }
        bits.list()
    }

    /// Launch core1 with the given entry/SP/VTOR (multicore boot protocol
    /// terminal step). Resets the CPU state machine, primes PC and SP
    /// from the boot params, applies VTOR to the per-core SCS, and clears
    /// any stale event/WFE/exception state — matching the SDK's
    /// `multicore_launch_core1()` contract.
    pub fn launch_core1(&mut self, entry: u32, sp: u32, vtor: u32) {
        self.apply_gates(false);
        let CpuCore::Arm(state) = &mut self.core1 else {
            if entry & 1 != 0 {
                self.halt_riscv(1, entry, "odd core1 entry");
                return;
            }
            self.core1 = riscv::core(1, &self.errata);
            let CpuCore::RiscV(h) = &mut self.core1 else {
                unreachable!()
            };
            h.set_pc(entry);
            h.csr_write_debug(0x305, vtor);
            h.set_reg(2, sp);
            self.global_monitor.clear_core(1);
            self.wfe_sleeping[1] = false;
            self.wfi_sleeping[1] = false;
            self.core1_running = true;
            return;
        };
        let observe = state.observe.take();
        *state = crate::cpu::CpuState::default();
        state.observe = observe;
        state.reg.set_pc(entry & !1); // strip Thumb bit, PC stores instr addr
        state.reg.set_sp_main(sp);
        self.nvic1 = Nvic::new();
        // The MPU is per-core PPB state: MPU_CTRL / regions reset with it.
        self.mpu1 = Mpu::new();
        // An RCP-fault NMI pended on a not-yet-launched core1 stays latched
        // (datasheet §3.6.3: asserted until warm reset; launch is not one).
        let nmi_latched = self.scs1.nmi_pending() || self.rcp.fault.is_some();
        self.scs1 = Scs::default();
        self.scs1.set_nmi_pending(nmi_latched);
        self.scs1.write(0xD08, vtor); // VTOR ← supplied vector table
        self.global_monitor.take_event(1);
        self.wfe_sleeping[1] = false;
        self.wfi_sleeping[1] = false;
        self.core1_running = true;
    }

    /// True once `launch_core1` has fired and core 1 is executing.
    pub fn core1_is_running(&self) -> bool {
        self.core1_running
    }

    /// Whether core `core_id` is currently sleeping on WFE. Exposed for
    /// tests / debugging.
    pub fn is_wfe_sleeping(&self, core_id: usize) -> bool {
        self.wfe_sleeping[core_id]
    }

    /// Whether core `core_id` is currently sleeping on WFI.
    pub fn is_wfi_sleeping(&self, core_id: usize) -> bool {
        self.wfi_sleeping[core_id]
    }

    /// Core `core_id`'s SEV / WFE event register. Diagnostic only.
    pub fn event_register(&self, core_id: usize) -> bool {
        self.global_monitor.event(core_id as u32)
    }

    /// Ticks run through the CPU-only batch path of `run_until` so far
    /// (including the tick whose instruction ended a batch). Diagnostic
    /// only: `step_one` never counts.
    pub fn batched_ticks(&self) -> u64 {
        self.batched_ticks
    }

    /// CPU-only windows opened by `run_until` so far. Diagnostic only:
    /// `step_one` never opens a window.
    pub fn batch_windows(&self) -> u64 {
        self.batch_windows
    }

    /// Fused ticks with core 1 stopped, including the exiting tick.
    /// Diagnostic only.
    pub fn fused_ticks(&self) -> u64 {
        self.fused_ticks
    }

    /// Ticks retired from validated blocks. A paired tick counts once.
    pub fn block_ticks(&self) -> u64 {
        self.block_ticks
    }

    /// Ticks that run_until skipped in O(1) because every running core slept. Diagnostic only
    pub fn asleep_skipped_ticks(&self) -> u64 {
        self.asleep_skipped_ticks
    }

    /// Entries into the fused awake-core loops. Diagnostic only.
    pub fn quiet_loop_entries(&self) -> u64 {
        self.quiet_loop_entries
    }

    /// Ticks that `run_until` skipped by fast-forwarding a proven polling
    /// loop. Diagnostic only: `step_one` never counts.
    pub fn poll_ff_ticks(&self) -> u64 {
        self.poll_ff_ticks
    }

    /// Fused ticks with core 1 running, including ticks with one sleeper.
    pub fn fused_dual_ticks(&self) -> u64 {
        self.fused_dual_ticks
    }

    /// Ticks that left a CPU-only or fused batch through the slow path.
    pub fn batch_exits(&self) -> u64 {
        self.batch_exits
    }

    /// The latched RCP fault, if any. It is held as an NMI on both cores
    /// until reset, so firmware that faults loops in its NMI handler rather
    /// than halting; this is how a host (snapshot dump) can still see it.
    pub fn rcp_fault(&self) -> Option<crate::cpu::rcp::RcpFaultKind> {
        self.rcp.fault
    }

    /// Wake a core sleeping in WFE and latch the event until its next WFE.
    pub fn signal_event(&mut self, core_id: u32) {
        match core_id {
            0 => {
                if let CpuCore::RiscV(h) = &mut self.core0 {
                    h.post_unblock();
                } else {
                    self.global_monitor.signal_event(0);
                }
                self.wfe_sleeping[0] = false;
            }
            _ => {
                if let CpuCore::RiscV(h) = &mut self.core1 {
                    h.post_unblock();
                } else {
                    self.global_monitor.signal_event(1);
                }
                self.wfe_sleeping[1] = false;
            }
        }
        if self.periph.sysctrl.clocks.asleep {
            self.select_gates();
        }
    }

    fn wake_after_losses(&mut self, lost: u8) {
        for (core, sleeping) in self.wfe_sleeping.iter_mut().enumerate() {
            *sleeping &= lost & (1 << core) == 0;
        }
    }

    /// Test-only: emulate a single `STR Rt, [SIO_WR]` from the given
    /// core. Mirrors the CPU bus path's FifoEvent handling — used by
    /// the multicore E2E tests to drive the boot protocol and FIFO
    /// round-trips without hand-assembling six handshake instructions.
    pub fn dispatch_sio_fifo_write_for_test(&mut self, core_id: u32, value: u32) {
        let effect = self.periph.sio.write(core_id, 0x054, value);
        if let SioWriteEffect::FifoEvent { target_core } = effect {
            self.handle_fifo_event(core_id, target_core);
        }
    }

    /// Execute one tick: step core0, then (if running) core1, then run
    /// the post-step settle phase once. core0 always wins ties — same
    /// deterministic ordering used by the RP2040 sibling.
    pub fn step_one(&mut self) -> bool {
        if self.halted || (self.is_dormant() && self.step_dormant()) {
            return !self.halted;
        }
        // Profile: count every `step_one` entry that proceeds past the
        // halt early-out (matches the RP2040 placement). Note that a
        // mid-step `step_core` halt still ticks this counter once — the
        // bump happens before either core executes.
        self.profile.inc_total_steps();
        if !self.step_core::<0>() {
            return false;
        }
        if self.core1_running && !self.step_core::<1>() {
            return false;
        }

        self.finish_tick()
    }

    #[cold]
    #[inline(never)]
    fn skip_xip_wait(&mut self, core: usize) -> bool {
        let Some(q) = &mut self.periph.qmi else {
            return false;
        };
        if core == 0 {
            q.advance_direct(&mut self.bus, self.current_tick.0);
        }
        let waiting = q.stalled(core, self.current_tick.0);
        if waiting {
            self.periph
                .sysctrl
                .busctrl
                .xip_wait(self.current_tick.0, q.waiting_bank(core));
        }
        waiting
    }

    #[inline(always)]
    fn finish_tick(&mut self) -> bool {
        // RP2350 settles peripherals at the incremented tick. Check here so
        // TRIGGER ends the writing tick without advancing virtual time.
        if self.current_tick.0 >= self.periph.sysctrl.watchdog.watchdog_deadline() {
            self.watchdog_reset();
        }

        self.current_tick = Tick(self.current_tick.0 + 1);
        self.settle_tick();
        !self.halted
    }

    /// [`Self::finish_tick`] for the batch loops, which have already advanced
    /// `current_tick` past the tick whose instruction broke the window. The
    /// watchdog test is kept on this out-of-line exit instead of before the
    /// loops' increment: testing first reshaped the fused loops and cost
    /// dma_memcpy_loop ~5.6 Ir/tick in the icount gate.
    #[cold]
    #[inline(never)]
    fn finish_break_tick(&mut self) -> bool {
        if self.current_tick.0 > self.periph.sysctrl.watchdog.watchdog_deadline() {
            self.current_tick = Tick(self.current_tick.0 - 1);
            self.watchdog_reset();
            self.current_tick = Tick(self.current_tick.0 + 1);
        }
        self.settle_tick();
        !self.halted
    }

    /// Post-CPU work for one virtual tick. The batch path calls this at the
    /// first event boundary or immediately after an MMIO/fault instruction.
    #[inline(always)]
    fn settle_tick(&mut self) {
        (self.periph.sysctrl.clocks.dispatch.settle)(self);
    }
    #[cold]
    fn settle_gated(&mut self) {
        self.select_gates();
        if self.periph.sysctrl.clocks.off & gate::PWM != 0 {
            self.periph.pwm.end_lazy(self.current_tick.0 - 1);
        }
        self.defer_gates(1);
        self.settle_with::<true>();
        self.select_gates();
    }
    #[inline(always)]
    fn settle_with<const GATED: bool>(&mut self) {
        let off = if GATED {
            self.periph.sysctrl.clocks.off
        } else {
            0
        };
        #[cfg(feature = "profile")]
        self.profile.end_lazy_pwm_resolves(self.current_tick.0 - 1);
        // Subsystem order: DMA → PIO. Reversed from P1
        // because PIO P2 wires DMA bus-master traffic to PIO TXF/RXF — a
        // mem→TXF push must happen *before* the consumer SM steps in the
        // same tick, otherwise a typical 1-deep-FIFO PIO program would
        // observe an empty TX FIFO and stall for one extra tick per word.
        // Mirrors `soc/rp2040/src/system.rs` (CPU0 → DMA → PIO).
        //
        // The `next_due` guard keeps the DMA hot path free when no channel
        // is active (idle DMA == zero cost); `assemble_dreq` is reached
        // only via `step_dma`.
        if self.dma.next_due(self.current_tick).is_some() && off & gate::DMA == 0 {
            self.step_dma();
        }

        // HSTX: CPU → DMA → HSTX → PIO → GPIO resolve.
        // After DMA so a DREQ-paced FIFO push is visible to the shifter in
        // the same tick, and before the PIO, whose outputs coupled mode
        // takes from its registers. `is_active()` is derived from HSTX state
        // so the idle path costs one check and re-arms by itself on a FIFO
        // write or EN rising. Stall cycles are not observable (no trace
        // sample, pads hold), so skipping them is exact.
        if self.periph.hstx.is_active() && off & gate::HSTX == 0 {
            self.step_hstx();
        }

        // PWM counter edges and DMA PWM writes must reach the pads in the
        // GPIO resolve below.
        if self.periph.apb_active {
            self.step_apb_blocks();
        }

        // PIO0/1/2: drive state-machine execution for any block whose
        // earliest SM next_due lands on the current tick. The `next_due()`
        // guard keeps the hot path near-zero-cost when no SM is enabled
        // (idle PIO == one Option load, no step). Each fired step marks
        // `gpio_dirty` so the FUNCSEL-merging `resolve_gpio()` below
        // observes the new `gpio_out`/`gpio_oe` in the same tick.
        //
        // `gpio_in` is sampled once and shared by all three blocks: PIO
        // input sampling is a per-tick snapshot of the pad inputs, and
        // PIO0 cannot influence what PIO1/2 sees on the same tick (the
        // pad re-resolution happens *after* all three step). The single-
        // shot snapshot also avoids three `gpio_pin_level()` calls on the
        // hot path.
        self.step_due_pio_and_settle_gpio();

        // Timer step: advance the alarm match machinery (latches raw INTR
        // bits) when alarms are armed, then sample each TIMER's INTS to
        // raise NVIC pending. The two phases are deliberately decoupled:
        //
        //   * `Timer::step` is the only place that touches `armed`/`raw_ints`
        //     based on the current tick, so the `has_armed_alarms()` guard
        //     is the right short-circuit for the *step* phase.
        //
        //   * NVIC routing is **level-sensitive on INTS = (INTR&INTE)|INTF**
        //     (Cortex-M33 / RP2350 datasheet §12.8). It must sample INTS
        //     even when no alarms are armed — INTF alone, or a late INTE
        //     enable after an unmasked alarm latched INTR, both produce a
        //     non-zero INTS that must reach the NVIC. Routing only the
        //     fire-mask returned by `step` (the previous behaviour) silently
        //     dropped those cases. This mirrors RP2040's `settle_timer_irqs`.
        if self.periph.timer0.has_armed_alarms() && off & (gate::REF_TICKS | gate::TIMER0) == 0 {
            self.periph.timer0.step(self.current_tick);
        }
        if self.periph.timer1.has_armed_alarms() && off & (gate::REF_TICKS | gate::TIMER1) == 0 {
            self.periph.timer1.step(self.current_tick);
        }

        // PL011 wire transitions complete frames before IRQ lines are sampled.
        let time = self.time();
        if self.periph.uart0.next_wire_due() <= time.0
            || self.periph.uart1.next_wire_due() <= time.0
        {
            self.step_uart(time.0);
        }

        // SysTick: one compare per core per tick; the
        // counter itself is evaluated lazily (`crate::systick`).
        let now = self.current_tick.0;
        if now >= self.scs0.next_systick() {
            self.scs0.systicks_advance(now);
        }
        if self.core1_running && now >= self.scs1.next_systick() {
            self.scs1.systicks_advance(now);
        }

        self.irq_lines = [0; 2];
        if self.periph.pio_irq_enabled() {
            self.settle_pio_irqs();
        }
        self.settle_timer_irqs();
        self.settle_sio_fifo_irqs();
        self.settle_uart_irqs();
        if now >= self.periph.irq_poll.min(self.periph.i2c_bus.due()) {
            self.settle_peripheral_irqs();
        }
        // DMA IRQ settle runs alongside the other peripheral IRQ samplers
        // at the end of the settle phase. step_dma already latched INTR at
        // the top of this tick under the DMA→PIO reorder, so sampling here
        // simply preserves the existing "sample after all peripherals
        // settled" ordering; PIO's later consumption of pushed words does
        // not touch DMA INTR/INTE/INTF.
        if off & gate::DMA == 0 {
            self.settle_dma_irqs();
        }

        // Arbitrate pending IRQs after peripherals settle.
        self.check_pending_irqs::<0>();
        if self.core1_running {
            self.check_pending_irqs::<1>();
        }
    }

    #[inline(never)]
    fn step_apb_blocks(&mut self) {
        // DMA ran earlier this tick; its PWM writes reach the pads in the
        // resolve that follows, as CPU writes do through `gpio_dirty`.
        if std::mem::take(&mut self.periph.apb_pads_dirty) {
            self.gpio_dirty = true;
        }
        if let Some(due) = self.periph.adc.next_due()
            && due <= self.time()
        {
            self.periph.adc.step(self.time());
        }
        // Resolve after PWM advances so counter edges reach the pad this tick.
        if self.periph.pwm.has_any_enabled() && self.periph.sysctrl.clocks.off & gate::PWM == 0 {
            // This tail steps the instruction tick after current_tick increments.
            self.periph.pwm.end_lazy(self.current_tick.0 - 1);
            self.observe_pwm_b_pins();
            if self.periph.pwm.needs_stepping() {
                self.periph.pwm.step();
                self.gpio_dirty = true;
            }
            let wraps = self.periph.pwm.take_wraps();
            if wraps != 0 {
                self.dma
                    .pwm_wrap_at(wraps, dma_master::minimum(&self.periph, 32));
            }
        }
    }

    #[inline(never)]
    fn settle_peripheral_irqs(&mut self) {
        let now = self.current_tick.0;
        if self.periph.window_due <= now {
            let time = self.time().0;
            if self.periph.sysctrl.clocks.resus.expire(time) {
                self.refresh_clocks();
            }
            if self.periph.sysctrl.clocks.read(0xd0, now) != 0 {
                self.pend_level_irq(30);
            }
            self.settle_sio_interrupts();
            let trng = &mut self.periph.sysctrl.rom.trng;
            if trng.due() <= now && self.periph.sysctrl.clocks.off & gate::TRNG == 0 {
                trng.sync(now);
                if trng.irq() {
                    self.pend_level_irq(39);
                }
                self.periph.refresh_irq_poll();
            }
            let s = &mut self.periph.sysctrl;
            if s.rom.otp.due() <= time && s.clocks.off & gate::REF_OTP == 0 {
                s.rom.otp.sync(time, self.periph.e28);
                if s.rom.otp.irq() {
                    self.pend_level_irq(38);
                }
                self.periph.refresh_irq_poll();
            }
            if self.periph.sysctrl.rom.powman.due() <= self.time().0
                && self.periph.sysctrl.clocks.off & gate::REF_POWMAN == 0
            {
                self.settle_power();
            }
            self.settle_usb();
        }
        let sio = &self.periph.sio;
        for (id, nvic) in [&mut self.nvic0, &mut self.nvic1].into_iter().enumerate() {
            for (irq, level) in [(27, sio.ns_fifo.irq(id)), (28, sio.ns_bell[id] != 0)] {
                if level {
                    self.irq_lines[id] |= 1 << irq;
                    if (id == 0 || self.core1_running) && !nvic.is_active(irq) {
                        nvic.set_pending(irq);
                    }
                }
            }
        }
        if self.periph.sysctrl.usb.irq {
            self.pend_level_irq(14);
        }
        if self.periph.i2c_bus.due() <= self.current_tick.0 {
            self.periph.sync_spi(self.current_tick.0);
            self.resolve_dirty_gpio();
            self.periph.sync_i2c(self.current_tick.0);
            if let Some(reason) = self
                .periph
                .i2c_bus
                .unsupported
                .as_ref()
                .or(self.periph.spi0.unsupported.as_ref())
                .or(self.periph.spi1.unsupported.as_ref())
                .or_else(|| self.periph.spi_bus.unsupported())
            {
                self.halted = true;
                self.halt_reason = Some(reason.clone());
            }
        }
        self.settle_spi_i2c_irqs();
        self.settle_adc_irqs();
        self.settle_pwm_irqs();
        if self.periph.io_bank0.irq_enabled() {
            self.sample_gpio_irq();
        }
        let p = &self.periph;
        for (bank, first, shift) in [(&p.io_bank0, 21, 0), (&p.sysctrl.io_qspi.pins.bank, 23, 56)] {
            if !bank.irq_enabled() {
                continue;
            }
            let ns = p.gpio_ns_mask() >> shift;
            for (id, nvic) in [&mut self.nvic0, &mut self.nvic1].into_iter().enumerate() {
                let pins = bank.pending_pins(id);
                for (irq, mask) in [(first, !ns), (first + 1, ns)] {
                    if pins & mask != 0 {
                        self.irq_lines[id] |= 1u64 << irq;
                        if (id == 0 || self.core1_running) && !nvic.is_active(irq) {
                            nvic.set_pending(irq);
                        }
                    }
                }
            }
        }
    }

    #[inline(never)]
    fn step_uart(&mut self, now: u64) {
        if self.periph.io_bank0.modem_active() {
            let pads = raw_pad_levels(&self.periph);
            let p = &mut self.periph;
            p.io_bank0
                .wire_boundary(now, pads, &mut p.uart0, &mut p.uart1);
        }
        if self.periph.uart0.next_wire_due() <= now {
            self.periph.uart0.commit_due_rx(now);
            self.periph.uart0.commit_due_tx(now);
            self.periph.uart0.commit_due_rt(now);
        }
        if self.periph.uart1.next_wire_due() <= now {
            self.periph.uart1.commit_due_rx(now);
            self.periph.uart1.commit_due_tx(now);
            self.periph.uart1.commit_due_rt(now);
        }
        if self.periph.io_bank0.modem_active() {
            self.resolve_dirty_gpio();
            self.periph.sample_modem(self.current_tick.0);
        }
    }

    fn sample_gpio_irq(&mut self) {
        let pads = banks(
            gpio_pin_level_lo_of(&self.resolved_gpio),
            gpio_pin_level_lo_of(&self.resolved_gpio_hi),
        );
        let external = banks(self.resolved_gpio.input(), self.resolved_gpio_hi.input());
        let p = &mut self.periph;
        p.io_bank0.sample_with_uart(
            pads,
            external,
            p.sysctrl.sys_clock.time(self.current_tick.0),
            [&p.uart0, &p.uart1],
        );
    }

    /// Step due PIO blocks using one pre-step pad snapshot, then resolve GPIO.
    /// Called after HSTX in the full settle path and after tick advance in batches.
    #[inline(always)]
    fn step_due_pio_and_settle_gpio(&mut self) {
        let tick = self.current_tick;
        if self.periph.pio0.is_due(tick)
            || self.periph.pio1.is_due(tick)
            || self.periph.pio2.is_due(tick)
        {
            self.step_pio_from_settled_pads();
        }
        if self.gpio_dirty {
            self.resolve_dirty_gpio();
        }
    }

    #[inline(never)]
    fn resolve_dirty_gpio(&mut self) {
        if self.periph.io_bank0.pads.history_dependent() {
            let previous = banks(
                gpio_pin_level_lo_of(&self.resolved_gpio),
                gpio_pin_level_lo_of(&self.resolved_gpio_hi),
            );
            self.periph.refresh_pad_input(previous);
        }
        self.resolved_gpio.set_input(self.periph.sio.gpio.input());
        self.resolved_gpio_hi
            .set_input(self.periph.sio.gpio_hi.input());
        resolve_gpio_with(
            &self.periph,
            &mut self.resolved_gpio,
            &mut self.resolved_gpio_hi,
            &mut self.profile,
        );
        self.sync_spi_pads();
        self.sample_strips();
        self.gpio_dirty = false;
    }
    #[inline(always)]
    fn sample_strips(&mut self) {
        if !self.periph.strips.is_empty() {
            self.periph.strips.sample(
                self.periph.sysctrl.sys_clock.time(self.current_tick.0),
                banks(
                    gpio_pin_level_lo_of(&self.resolved_gpio),
                    gpio_pin_level_lo_of(&self.resolved_gpio_hi),
                ),
            );
        }
    }
    fn sync_spi_pads(&mut self) {
        self.periph.spi_bus.pads(
            &self.periph.io_bank0,
            banks(
                gpio_pin_level_lo_of(&self.resolved_gpio),
                gpio_pin_level_lo_of(&self.resolved_gpio_hi),
            ),
        );
    }

    /// A CPU or DMA pad write earlier in this tick must reach the PIO inputs now,
    /// so it is resolved before the snapshot that all three blocks share.
    #[inline(never)]
    fn step_pio_from_settled_pads(&mut self) {
        if self.gpio_dirty {
            self.resolve_dirty_gpio();
        }
        let relocated = self.periph.relocated()
            || self.periph.io_bank0.has_overrides()
            || self.periph.io_bank0.pads.ie != (1 << 48) - 1;
        self.periph.step_pio(
            self.current_tick,
            &self.resolved_gpio,
            &self.resolved_gpio_hi,
            relocated,
            false,
        );
        self.gpio_dirty = true;
        #[cfg(feature = "profile")]
        self.profile.lazy_pwm_pio_post_resolve();
    }

    fn observe_pwm_b_pins(&mut self) {
        let lo = gpio_pin_level_lo_of(&self.resolved_gpio);
        let hi = (self.resolved_gpio_hi.out() & self.resolved_gpio_hi.oe())
            | (self.resolved_gpio_hi.input() & !self.resolved_gpio_hi.oe());
        let pins = self.periph.io_bank0.inputs(banks(lo, hi));
        let (lo, hi) = (pins as u32, (pins >> 32) as u32);
        for slice in 0..self.periph.pwm.num_slices() {
            if !self.periph.pwm.slice_enabled(slice)
                || self.periph.pwm.slice_divmode_raw(slice) == 0
            {
                continue;
            }
            let pin = 2 * (slice % 8) + 1;
            let high = if slice < 8 {
                lo & (1 << pin) != 0
            } else {
                hi & (1 << pin) != 0
            };
            if self.periph.pwm.observe_b_pin(slice, high) {
                self.gpio_dirty = true;
            }
        }
    }

    #[cold]
    fn fetch_blocked<const CORE: u32>(&mut self) -> bool {
        let clocks = &mut self.periph.sysctrl.clocks;
        let delay = clocks.restart(CORE as usize);
        if delay != 0 {
            clocks.set_restart(CORE as usize, delay - 1);
            return true;
        }
        if clocks.waits_apb(CORE as usize, self.current_tick.0) {
            return true;
        }
        if clocks.bus_until <= self.current_tick.0 {
            return false;
        }
        if self
            .periph
            .sysctrl
            .busctrl
            .stalled(CORE as usize, self.current_tick.0)
        {
            return true;
        }
        let pc = match if CORE == 0 { &self.core0 } else { &self.core1 } {
            CpuCore::Arm(c) => c.reg.pc(),
            CpuCore::RiscV(h) => h.pc(),
        };
        if self.periph.sysctrl.clocks.infra_off & gate::infra(pc) != 0
            || self
                .periph
                .sysctrl
                .syscfg
                .memory
                .blocked::<true>(pc, self.current_tick.0)
        {
            self.halted = true;
            self.halt_reason = Some(format!(
                "instruction fetch from memory without a clock, in reset or powered down at {pc:#x}"
            ));
            return true;
        }
        false
    }

    /// Execute one instruction on `core_id`, including the WFE / WFI sleep
    /// handling (event-register consume dance) and EXC_RETURN unstacking.
    /// Returns `false` if a CPU error halted the system.
    fn step_core<const CORE: u32>(&mut self) -> bool {
        let core_id = CORE;
        self.batch_break = false;
        if self.periph.sysctrl.psm.read(4) & ((1 << (24 + CORE)) - 1) != 0 {
            return true;
        }
        if self.bus.xip().size() == 0 && self.skip_xip_wait(CORE as usize) {
            return true;
        }
        // WFE / WFI sleep: skip execution until a wakeup event. The cycle
        // is still consumed by the system tick — sleeping cores are dormant
        // w.r.t. their own bus traffic but the tick advances.
        if self.wfe_sleeping[core_id as usize] | self.wfi_sleeping[core_id as usize] {
            return true;
        }

        if self.periph.sysctrl.clocks.cpu_until > self.current_tick.0
            && self.fetch_blocked::<CORE>()
        {
            return !self.halted;
        }
        let (state, nvic, scs, mpu, bus, periph, dma, rcp, monitor) = {
            // Borrow split by core_id so we hand a single mutable slot per
            // peripheral to the SystemBus without aliasing.
            let core = if core_id == 0 {
                &mut self.core0
            } else {
                &mut self.core1
            };
            let CpuCore::Arm(state) = core else {
                return self.step_riscv(core_id);
            };
            let (nvic, scs, mpu) = if core_id == 0 {
                (&mut self.nvic0, &mut self.scs0, &mut self.mpu0)
            } else {
                (&mut self.nvic1, &mut self.scs1, &mut self.mpu1)
            };
            (
                state,
                nvic,
                scs,
                mpu,
                &mut self.bus,
                &mut self.periph,
                &mut self.dma,
                &mut self.rcp,
                &mut self.global_monitor,
            )
        };
        let decode_cache = &mut self.decode_cache;

        let mut effects = BusEffects {
            gpio_dirty: self.gpio_dirty,
            ..BusEffects::default()
        };
        // Pre-execution PC / ITSTATE: `FaultPolicy::HaltBeforeDelivery`
        // rewinds an SVC (which retires before `SvcCall` is returned) so
        // the halt leaves PC on the SVC, as before fault delivery existed.
        let (pc_before, it_before) = (state.pc(), state.it_state);
        // MPU policy inputs, fixed for the instruction: the context's
        // privilege (also needed with the MPU off, for the privileged-only
        // MPU registers) and whether its execution priority is negative
        // (only computed with the MPU on, and call-free so the MPU-off path
        // carries no spills).
        let privileged = crate::cpu::coproc::is_privileged(state);
        let negative = mpu_negative_priority(mpu, state, scs);
        let restriction = restriction(privileged, scs, periph);
        let result = {
            let sys_bus = SystemBus {
                bus,
                periph,
                dma,
                monitor,
                tick: self.current_tick,
                local: CoreBusBinding {
                    arm_privileged: Some(privileged),
                    nvic,
                    scs,
                    irq_mask: crate::sysexc::icsr_mask_of(state),
                    core_id,
                },
                effects: &mut effects,
            };
            let mut ports = CoprocPorts {
                rcp: Some(RcpPort {
                    rcp,
                    core_id: core_id as usize,
                }),
            };
            let mut cpu_bus = MpuCheckedBus::from_policies(
                sys_bus,
                MpuPolicy::new(mpu, privileged, negative, restriction),
            );
            execute_one_cached(state, &mut cpu_bus, &(), &mut ports, decode_cache)
        };
        self.finish_core_step(core_id, result, effects, pc_before, it_before)
    }

    #[cold]
    #[inline(never)]
    fn retry_unmapped_core_step(
        &mut self,
        core_id: u32,
        pc_before: u32,
        effects: &mut BusEffects,
    ) -> Result<(), crate::cpu::execute::CpuError> {
        let (state, nvic, scs, mpu, bus, periph, dma, rcp, monitor) = {
            let core = if core_id == 0 {
                &mut self.core0
            } else {
                &mut self.core1
            };
            let CpuCore::Arm(state) = core else {
                unreachable!("checked above")
            };
            let (nvic, scs, mpu) = if core_id == 0 {
                (&mut self.nvic0, &mut self.scs0, &mut self.mpu0)
            } else {
                (&mut self.nvic1, &mut self.scs1, &mut self.mpu1)
            };
            (
                state,
                nvic,
                scs,
                mpu,
                &mut self.bus,
                &mut self.periph,
                &mut self.dma,
                &mut self.rcp,
                &mut self.global_monitor,
            )
        };
        let privileged = crate::cpu::coproc::is_privileged(state);
        let negative = mpu_negative_priority(mpu, state, scs);
        let restriction = restriction(privileged, scs, periph);
        let sys_bus = SystemBus {
            bus,
            periph,
            dma,
            monitor,
            tick: self.current_tick,
            local: CoreBusBinding {
                arm_privileged: Some(privileged),
                nvic,
                scs,
                irq_mask: crate::sysexc::icsr_mask_of(state),
                core_id,
            },
            effects,
        };
        let mut ports = CoprocPorts {
            rcp: Some(RcpPort {
                rcp,
                core_id: core_id as usize,
            }),
        };
        let wrapper = LenientBus::new(
            sys_bus,
            self.lenient_mmio.as_mut().expect("lenient MMIO enabled"),
            pc_before,
            self.current_tick.0,
            RpPolicy {
                lookup: crate::silicon_map::slave_for_address,
                exclusive_write_success: false,
            },
        );
        let mut cpu_bus = MpuCheckedBus::from_policies(
            wrapper,
            MpuPolicy::new(mpu, privileged, negative, restriction),
        );
        execute_one_cached(state, &mut cpu_bus, &(), &mut ports, &mut self.decode_cache)
    }

    #[inline(always)]
    fn finish_core_step(
        &mut self,
        core_id: u32,
        result: Result<(), crate::cpu::execute::CpuError>,
        effects: BusEffects,
        pc_before: u32,
        it_before: u8,
    ) -> bool {
        let state = if core_id == 0 {
            &self.core0
        } else {
            &self.core1
        };
        let CpuCore::Arm(state) = state else {
            unreachable!("checked above")
        };
        // Keep the per-instruction retire path independent of rare features.
        // EXC_RETURN and the FNC_RETURN range both lie at or above
        // 0xF000_0000 (XN), so a lower PC cannot start an exception return.
        if result.is_ok()
            && !state.sev_requested
            && !state.wfe_requested
            && !state.wfi_requested
            && effects.deferred.is_none()
            && !effects.fifo_drained
            && state.pc() < 0xF000_0000
        {
            self.gpio_dirty = effects.gpio_dirty;
            self.batch_break = effects.mmio_accessed;
            self.profile.inc_cpu_steps();
            return true;
        }
        self.finish_core_step_slow(core_id, result, effects, pc_before, it_before)
    }

    #[cold]
    #[inline(never)]
    fn finish_core_step_slow(
        &mut self,
        core_id: u32,
        result: Result<(), crate::cpu::execute::CpuError>,
        effects: BusEffects,
        pc_before: u32,
        it_before: u8,
    ) -> bool {
        self.finish_core_step_full(core_id, result, effects, pc_before, it_before)
    }

    /// A deep sleep deasserts the clock request (EPPB SLEEPCTRL). Only sleep
    /// entry deviates from silicon, so a WFI (or sleep on exit) with a wake-up
    /// event already pending records nothing. Judged when the core would fall
    /// asleep: an interrupt that arrives later in the tick ends a real sleep.
    #[cold]
    #[inline(never)]
    fn record_deep_sleep(
        leniency: &mut crate::leniency::LeniencyBits,
        wfi: Option<(&crate::cpu::CpuState, &Scs, &Nvic)>,
    ) {
        if let Some((state, scs, nvic)) = wfi
            && crate::sysexc::has_wfi_wake_event(state, scs, nvic)
        {
            return;
        }
        leniency.record(Leniency::DeepSleepAsSleep);
    }

    /// The complete post-instruction sequence. The fused loops' quiet exits
    /// inline it as they did before the `step_one` split: routing them
    /// through the cold copy reshaped the fused loops (execute_data_proc
    /// stopped being inlined, dma_memcpy_loop +12 Ir/tick), see §10.13.
    #[inline(always)]
    fn finish_core_step_full(
        &mut self,
        core_id: u32,
        result: Result<(), crate::cpu::execute::CpuError>,
        effects: BusEffects,
        pc_before: u32,
        it_before: u8,
    ) -> bool {
        let (state, peer) = if core_id == 0 {
            (&mut self.core0, &mut self.core1)
        } else {
            (&mut self.core1, &mut self.core0)
        };
        let CpuCore::Arm(state) = state else {
            unreachable!("checked above")
        };
        self.gpio_dirty = effects.gpio_dirty;
        self.batch_break = effects.mmio_accessed || result.is_err();
        let (mut deferred, fifo_drained) = (effects.deferred, effects.fifo_drained);

        match result {
            Ok(()) => {
                // Profile: one CPU instruction successfully retired on this
                // core. In dual-core mode this fires up to twice per
                // step_one (CPU0 + CPU1) — mirrors RP2040 step_cpu counting.
                self.profile.inc_cpu_steps();
            }
            Err(e) => {
                return self.handle_core_error(
                    core_id,
                    e,
                    pc_before,
                    it_before,
                    deferred,
                    fifo_drained,
                );
            }
        }

        // SEV: broadcast event to both cores (per ARMv8-M ARM B5).
        if state.sev_requested {
            state.sev_requested = false;
            if let CpuCore::RiscV(h) = peer {
                h.post_unblock();
            }
            self.global_monitor.signal_event(0);
            self.global_monitor.signal_event(1);
            self.wfe_sleeping[0] = false;
            self.wfe_sleeping[1] = false;
        }

        let scs = if core_id == 0 { &self.scs0 } else { &self.scs1 };
        // WFE: if event register is set, consume it and continue running;
        // otherwise transition into sleep (will be skipped next tick until
        // an event arrives).
        if state.wfe_requested {
            state.wfe_requested = false;
            if !self.global_monitor.take_event(core_id) {
                self.wfe_sleeping[core_id as usize] = true;
                if scs.eppb_read(8) & 1 == 0 || scs.scr() & 4 != 0 {
                    self.periph.sysctrl.clocks.set_restart(core_id as usize, 5);
                    self.batch_break = true;
                }
                self.batch_break |= self.periph.sysctrl.clocks.dispatch.configured;
                if scs.scr() & crate::scs::scr::SLEEPDEEP != 0 {
                    Self::record_deep_sleep(&mut self.periph.sysctrl.leniency, None);
                }
            }
        }

        if state.wfi_requested {
            state.wfi_requested = false;
            let nvic = if core_id == 0 {
                &self.nvic0
            } else {
                &self.nvic1
            };
            // An already pending wake event leaves the clock request asserted.
            if !crate::sysexc::has_wfi_wake_event(state, scs, nvic) {
                self.wfi_sleeping[core_id as usize] = true;
                if scs.eppb_read(8) & 1 == 0 || scs.scr() & 4 != 0 {
                    self.periph.sysctrl.clocks.set_restart(core_id as usize, 5);
                    self.batch_break = true;
                }
                self.batch_break |= self.periph.sysctrl.clocks.dispatch.configured;
            }
            if scs.scr() & crate::scs::scr::SLEEPDEEP != 0 {
                Self::record_deep_sleep(
                    &mut self.periph.sysctrl.leniency,
                    Some((state, scs, nvic)),
                );
            }
        }

        if let CpuCore::Arm(state) = (if core_id == 0 {
            &self.core0
        } else {
            &self.core1
        }) && (state.pc() >= 0xF000_0000
            || matches!(deferred, Some(Deferred::SecurityState { .. })))
        {
            self.handle_deferred_side_effects(core_id, deferred.take(), false);
            if !self.finish_return_with_security(core_id, pc_before) {
                return false;
            }
        }

        if deferred.is_some() || fifo_drained {
            self.handle_deferred_side_effects(core_id, deferred, fifo_drained);
        }

        true
    }

    /// SCR.SLEEPONEXIT: the WFI sleep that an exception return starts.
    fn sleep_on_exit(&mut self, core_id: u32) {
        let (core, nvic, scs) = if core_id == 0 {
            (&self.core0, &self.nvic0, &self.scs0)
        } else {
            (&self.core1, &self.nvic1, &self.scs1)
        };
        let CpuCore::Arm(state) = core else {
            unreachable!("checked by the caller")
        };
        if crate::sysexc::has_wfi_wake_event(state, scs, nvic) {
            return;
        }
        self.wfi_sleeping[core_id as usize] = true;
        if scs.eppb_read(8) & 1 == 0 || scs.scr() & 4 != 0 {
            self.periph.sysctrl.clocks.set_restart(core_id as usize, 5);
            self.batch_break = true;
        }
        if scs.scr() & crate::scs::scr::SLEEPDEEP != 0 {
            Self::record_deep_sleep(&mut self.periph.sysctrl.leniency, Some((state, scs, nvic)));
        }
    }

    /// Run an exception operation of a core that has the Security Extension.
    /// `None` means that the core locked up.
    fn with_secure_core<T>(
        &mut self,
        core_id: u32,
        operation: impl FnOnce(&mut SecureCore<'_, FrameBus<'_>>) -> Result<T, Lockup>,
    ) -> Option<T> {
        let (core, nvic, scs, mpu) = if core_id == 0 {
            (
                &mut self.core0,
                &mut self.nvic0,
                &mut self.scs0,
                &mut self.mpu0,
            )
        } else {
            (
                &mut self.core1,
                &mut self.nvic1,
                &mut self.scs1,
                &mut self.mpu1,
            )
        };
        let CpuCore::Arm(state) = core else {
            unreachable!("only an Arm core has the Security Extension");
        };
        let mut bus = FrameBus {
            bus: &mut self.bus,
            periph: &mut self.periph,
            tick: self.current_tick,
            monitor: &mut self.global_monitor,
            wfe_sleeping: &mut self.wfe_sleeping,
            core_id,
        };
        let result = operation(&mut SecureCore {
            core: core_id,
            state,
            scs,
            nvic,
            mpu,
            bus: &mut bus,
            halt_on_fault: self.fault_policy == FaultPolicy::HaltBeforeDelivery,
            stop: None,
        });
        match result {
            Ok(value) => Some(value),
            Err(lockup) => {
                self.enter_lockup(lockup);
                None
            }
        }
    }

    /// Complete a branch to EXC_RETURN or FNC_RETURN. False on lockup.
    #[cold]
    #[inline(never)]
    fn finish_return_with_security(&mut self, core_id: u32, pc_before: u32) -> bool {
        use crate::sysexc::security::Return;
        let core = if core_id == 0 {
            &self.core0
        } else {
            &self.core1
        };
        let CpuCore::Arm(state) = core else {
            unreachable!("checked by the caller")
        };
        let pc = state.pc();
        if mimop_cortex_m::v7m::security::is_fnc_return(pc) {
            self.batch_break = true;
            return self
                .with_secure_core(core_id, |core| core.function_return(pc_before))
                .is_some();
        }
        if state.mode() != crate::cpu::ExecMode::Handler || pc < 0xFF00_0000 {
            return true;
        }
        self.batch_break = true;
        let Some(outcome) = self.with_secure_core(core_id, |core| core.exception_return(pc)) else {
            return false;
        };
        self.global_monitor.signal_event(core_id);
        if let Return::Unstacked { sleep: true } = outcome {
            self.sleep_on_exit(core_id);
        }
        true
    }

    #[cold]
    #[inline(never)]
    fn handle_rom_mmio_effect(&mut self, core_id: u32, effect: sysctrl::PendingRomAction) {
        if let Some(reason) = effect.halt_reason {
            self.halted = true;
            self.halt_reason = Some(reason.into());
            return;
        }
        if effect.glitch_reset {
            self.chip_reset(26);
            return;
        }
        if effect.psm_reset != 0 {
            self.apply_reset_domains(effect.psm_reset, 0);
            self.refresh_clocks();
        }
        if effect.systick_sync {
            self.sync_systick();
        }
        if effect.proc1_hold {
            self.apply_proc1_psm_transition(true);
        } else if effect.proc1_release {
            self.apply_proc1_psm_transition(false);
        }
        if effect.sysresetreq {
            self.apply_reset_domains(1 << (23 + core_id), 0);
            self.periph.sysctrl.watchdog.clear_reason();
        }
    }

    /// Whether [`Self::fix_sys_clock`] is in effect.
    pub fn sys_clock_fixed(&self) -> bool {
        self.periph.sysctrl.sys_clock.fixed()
    }

    /// Keeps clk_sys at its nominal frequency whatever the firmware selects. The setting
    /// survives resets and [`Self::reset_for_load`].
    pub fn fix_sys_clock(&mut self, fixed: bool) {
        self.periph.fix_sys_clock(self.current_tick.0, fixed);
        self.sync_systick();
    }

    pub fn configure_xip_cache(&mut self, exact: bool, strict: bool) {
        if let Some(q) = self.periph.qmi.as_mut() {
            q.configure_cache(&mut self.bus, exact, strict);
        }
    }
    /// The `Err` arm of [`Self::step_core`]: classify the CPU error and
    /// deliver the fault, or halt. Out of line and cold so the per-
    /// instruction path carries none of it.
    #[cold]
    #[inline(never)]
    fn handle_core_error(
        &mut self,
        core_id: u32,
        e: crate::cpu::execute::CpuError,
        pc_before: u32,
        it_before: u8,
        deferred: Option<Deferred>,
        fifo_drained: bool,
    ) -> bool {
        if let crate::cpu::execute::CpuError::CoprocessorFault {
            kind: crate::cpu::rcp::RcpFaultKind::Wait(delay),
        } = e
        {
            let until = &mut self.rcp.until[core_id as usize];
            if *until <= self.current_tick.0 {
                *until = self.current_tick.0.saturating_add(delay.into());
            }
            return true;
        }
        if let Some(a) = self.periph.qmi.as_ref().and_then(crate::qmi::Qmi::fault) {
            self.halted = true;
            self.halt_reason = Some(format!("stale XIP read at {a:#010x}"));
            return false;
        }
        if let crate::cpu::execute::CpuError::FpOwnership = e {
            self.handle_deferred_side_effects(core_id, deferred, fifo_drained);
            self.batch_break = true;
            use crate::sysexc::security::Preserve;
            return match self.with_secure_core(core_id, |core| core.preserve_fp_state()) {
                // The handler of the failed save is due.
                Some(Preserve::Terminated) => true,
                Some(Preserve::Done) => {
                    let running = if core_id == 0 {
                        self.step_core::<0>()
                    } else {
                        self.step_core::<1>()
                    };
                    self.batch_break = true;
                    running
                }
                None => false,
            };
        }
        let mut e = e;
        let mut deferred = deferred;
        let mut fifo_drained = fifo_drained;
        if matches!(
            e,
            crate::cpu::execute::CpuError::BusError(BusError::Unmapped { .. })
        ) && self.lenient_mmio.is_some()
        {
            let mut effects = BusEffects {
                gpio_dirty: self.gpio_dirty,
                deferred,
                fifo_drained,
                ..BusEffects::default()
            };
            let result = self.retry_unmapped_core_step(core_id, pc_before, &mut effects);
            // A committed SRAM write still owes a wakeup if the retry
            // reports another side effect.
            if let Some(Deferred::ReservationLost { core }) = deferred
                && effects.deferred != deferred
            {
                self.wfe_sleeping[core as usize] = false;
            }
            deferred = effects.deferred.or(deferred);
            fifo_drained |= effects.fifo_drained;
            self.gpio_dirty = effects.gpio_dirty;
            self.batch_break = true;
            match result {
                Ok(()) => {
                    effects.deferred = deferred;
                    effects.fifo_drained = fifo_drained;
                    effects.mmio_accessed = true;
                    return self.finish_core_step(core_id, Ok(()), effects, pc_before, it_before);
                }
                Err(retry_error) => e = retry_error,
            }
        }
        if let crate::cpu::execute::CpuError::BusError(BusError::Unmapped { address }) = &e
            && matches!(*address & !0x3fff, 0x4003_0000 | 0x4004_0000)
        {
            self.halted = true;
            self.halt_reason =
                Some("unsupported: IO_QSPI interrupt requires bit-level QMI traffic".into());
            return false;
        }
        let cause = match self.fault_policy {
            FaultPolicy::Deliver => {
                let (core, scs) = if core_id == 0 {
                    (&self.core0, &self.scs0)
                } else {
                    (&self.core1, &self.scs1)
                };
                let CpuCore::Arm(state) = core else {
                    unreachable!("checked above")
                };
                crate::sysexc::classify_for(&e, state, scs)
            }
            FaultPolicy::HaltBeforeDelivery => {
                if matches!(e, crate::cpu::execute::CpuError::SvcCall { .. }) {
                    let core = if core_id == 0 {
                        &mut self.core0
                    } else {
                        &mut self.core1
                    };
                    let CpuCore::Arm(state) = core else {
                        unreachable!("checked above")
                    };
                    state.set_pc(pc_before);
                    state.it_state = it_before;
                }
                None
            }
        };
        // A fault does not undo committed stores or FIFO reads, so their
        // events are owed even when the instruction does not retire.
        self.handle_deferred_side_effects(core_id, deferred, fifo_drained);
        if self.fault_policy == FaultPolicy::Deliver
            && let crate::cpu::execute::CpuError::CoprocessorFault { kind } = e
        {
            return self.deliver_rcp_fault(core_id, pc_before, kind);
        }
        let Some(cause) = cause else {
            if matches!(e, crate::cpu::execute::CpuError::Breakpoint { .. })
                && let Some((code, name)) = crate::bootrom::unimplemented_function_at(pc_before)
            {
                if matches!(self.boot_mode, bootrom::BootMode::DirectElf)
                    && self.direct_rom_call(core_id, code).is_some()
                {
                    return true;
                }
                self.halted = true;
                self.halt_reason = Some(format!(
                    "unimplemented RP2350 boot ROM function '{}' ({name})",
                    String::from_utf8_lossy(&code)
                ));
                return false;
            }
            let context = self.fault_context_suffix(core_id);
            self.halted = true;
            self.halt_reason = Some(format!("core{core_id} cpu error: {e:?}{context}"));
            return false;
        };
        // Architectural fault: the faulting instruction did not retire (SVC
        // did — PC already points past it). Deliver through the common
        // system-exception entry path.
        self.deliver_sync_fault(core_id, cause)
    }

    /// Deferred side effects of one instruction's bus accesses.
    fn handle_deferred_side_effects(
        &mut self,
        core_id: u32,
        deferred: Option<Deferred>,
        fifo_drained: bool,
    ) {
        // Inter-core FIFO write side-effect: target core gets an event
        // (wakes from WFE) and the SIO_IRQ_FIFO routing is sampled at
        // settle time below.
        if let Some(deferred) = deferred {
            if let Deferred::RomAction = deferred {
                let effect = self.periph.sysctrl.rom.take_pending_action();
                self.handle_rom_mmio_effect(core_id, effect);
            } else if let Deferred::FifoPush { target } = deferred {
                self.handle_fifo_event(core_id, target);
            } else if let Deferred::NsPush { target } = deferred {
                self.signal_event(target);
            } else if let Deferred::ReservationLost { core } = deferred {
                self.wfe_sleeping[core as usize] = false;
            } else if let Deferred::SecurityState { reservation_lost } = deferred {
                if let Some(core) = reservation_lost {
                    self.wfe_sleeping[core as usize] = false;
                }
                self.follow_security_state(core_id);
            }
        }
        // Inter-core FIFO drain side-effect: when this core popped a value
        // from its RX FIFO, the *sender* core's TX-RDY rose and it must
        // wake from any `multicore_fifo_push_blocking`-style WFE spin.
        // (The SDK push-blocking primitive uses WFE between full→drain
        // events; without this wake it would sleep forever after filling
        // the 4-deep FIFO.)
        if fifo_drained {
            let sender = if core_id == 0 { 1 } else { 0 };
            self.signal_event(sender);
        }
    }

    /// A register of the System Control Space as a debugger reads it, in the
    /// bank of one security state.
    fn peek_scs(&self, core: usize, non_secure: bool, offset: u32) -> u32 {
        let (scs, nvic, mpu, cpu) = if core == 0 {
            (&self.scs0, &self.nvic0, &self.mpu0, &self.core0)
        } else {
            (&self.scs1, &self.nvic1, &self.mpu1, &self.core1)
        };
        if SCS_MPU.contains(&offset) {
            let mpu = if non_secure == scs.non_secure() {
                mpu
            } else {
                &scs.ns_mpu
            };
            return mpu.read(offset - SCS_MPU.start);
        }
        let status = match cpu {
            CpuCore::Arm(cpu) if offset == SCS_ICSR => {
                crate::sysexc::icsr_status(scs, nvic, crate::sysexc::icsr_mask_of(cpu))
            }
            _ => 0,
        };
        let word = if non_secure {
            nvic.ns_read_reg(offset)
        } else {
            nvic.read_reg(offset)
        };
        status
            | word.unwrap_or_else(|| match offset {
                SCS_ITNS0 | SCS_ITNS1 if !non_secure => nvic.itns(usize::from(offset == SCS_ITNS1)),
                crate::systick::SYST_CSR..=crate::systick::SYST_CALIB => {
                    scs.bank(non_secure).read(offset)
                }
                _ if non_secure => scs.ns_read(offset),
                _ => scs.read(offset),
            })
    }

    /// The write that belongs to [`Self::peek_scs`].
    fn poke_scs(&mut self, core: usize, non_secure: bool, offset: u32, value: u32) {
        let now = self.current_tick.0;
        let (scs, nvic, mpu) = if core == 0 {
            (&mut self.scs0, &mut self.nvic0, &mut self.mpu0)
        } else {
            (&mut self.scs1, &mut self.nvic1, &mut self.mpu1)
        };
        if SCS_MPU.contains(&offset) {
            let mpu = if non_secure == scs.non_secure() {
                mpu
            } else {
                &mut scs.ns_mpu
            };
            return mpu.write(offset - SCS_MPU.start, value);
        }
        let mut local = CoreBusBinding {
            arm_privileged: Some(true),
            nvic,
            scs,
            irq_mask: Default::default(),
            core_id: core as u32,
        };
        if non_secure {
            return local.write_scs_ns(offset, value, now);
        }
        match offset {
            crate::systick::SYST_CSR..=crate::systick::SYST_CALIB => {
                local.scs.systick_write(offset, value, now);
            }
            SCS_ITNS0 | SCS_ITNS1 => {
                local.nvic.set_itns(usize::from(offset == SCS_ITNS1), value);
            }
            _ => {
                if !local.nvic.write_reg(offset, value) {
                    local.scs.write(offset, value);
                }
            }
        }
    }

    /// Bring the registers outside the CPU to the bank it uses now.
    #[cold]
    fn follow_security_state(&mut self, core_id: u32) {
        let (core, scs, mpu) = if core_id == 0 {
            (&self.core0, &mut self.scs0, &mut self.mpu0)
        } else {
            (&self.core1, &mut self.scs1, &mut self.mpu1)
        };
        if let CpuCore::Arm(state) = core {
            scs.follow_security_state(state.security_context(), mpu);
        }
    }

    /// Fault-status context appended to a cpu-error halt raised while a
    /// fault handler runs (e.g. pico-sdk's default `isr_hardfault` is
    /// `bkpt #0`), so the original CFSR / HFSR stay visible in the halt
    /// reason. Empty outside fault handlers.
    fn fault_context_suffix(&self, core_id: u32) -> String {
        let scs = if core_id == 0 { &self.scs0 } else { &self.scs1 };
        let active = scs.vectactive();
        if !(2..=7).contains(&active) {
            return String::new();
        }
        format!(
            " (in exception {active}, CFSR={:#010x} HFSR={:#010x}{})",
            scs.cfsr(),
            scs.hfsr(),
            bfar_suffix(scs)
        )
    }

    /// Sync TIMER0/TIMER1 INTS lines to **both** cores' NVICs. RP2350 routes
    /// TIMER0 alarms to IRQ 0..3 and TIMER1 alarms to IRQ 4..7. The signal
    /// is level-sensitive: INTS bit `i` non-zero ⇒ IRQ pending. Skip
    /// already-active IRQs to avoid spurious re-entry between when the
    /// handler clears the source (W1C on INTR) and when execution returns.
    ///
    /// In the multicore MVP, both NVIC0 and NVIC1 see the same TIMER
    /// lines — this matches RP2350 hardware (peripheral IRQs are wired to
    /// both cores; firmware enables ISER on the core that should service).
    #[inline(always)]
    fn settle_timer_irqs(&mut self) {
        // Profile: every settle pass counts, even if neither timer has
        // armed alarms — the settle phase is the "did any timer route an
        // INTS into NVIC" pulse on the schedule. Matches the rp2040
        // baseline (one settle bump per step_one).
        self.profile.inc_timer_settles();
        let core1_running = self.core1_running;
        if self.periph.timer0.has_irq_enabled()
            && self.periph.sysctrl.clocks.off & gate::TIMER0 == 0
        {
            let ints = self.periph.timer0.read(self.current_tick, 0x48);
            self.irq_lines[0] |= (ints & 0xF) as u64;
            self.irq_lines[1] |= (ints & 0xF) as u64;
            for i in 0..4u8 {
                if ints & (1 << i) != 0 {
                    if !self.nvic0.is_active(i) {
                        self.nvic0.set_pending(i);
                    }
                    if core1_running && !self.nvic1.is_active(i) {
                        self.nvic1.set_pending(i);
                    }
                }
            }
        }
        if self.periph.timer1.has_irq_enabled()
            && self.periph.sysctrl.clocks.off & gate::TIMER1 == 0
        {
            let ints = self.periph.timer1.read(self.current_tick, 0x48);
            self.irq_lines[0] |= ((ints & 0xF) as u64) << 4;
            self.irq_lines[1] |= ((ints & 0xF) as u64) << 4;
            for i in 0..4u8 {
                let irq = 4 + i;
                if ints & (1 << i) != 0 {
                    if !self.nvic0.is_active(irq) {
                        self.nvic0.set_pending(irq);
                    }
                    if core1_running && !self.nvic1.is_active(irq) {
                        self.nvic1.set_pending(irq);
                    }
                }
            }
        }
    }

    /// RP2350 UARTINTR is PL011 MIS on IRQ 33/34, wired to both cores.
    #[inline(always)]
    fn settle_uart_irqs(&mut self) {
        // With both masks clear, neither PL011 can drive a line. Direct IMSC
        // writes remain visible; the idle cost is two mask reads and a branch.
        if !self.periph.uart0.has_irq_enabled() && !self.periph.uart1.has_irq_enabled() {
            return;
        }
        for (irq, asserted) in [
            (33u8, self.periph.uart0.has_pending_interrupt()),
            (34u8, self.periph.uart1.has_pending_interrupt()),
        ] {
            if !asserted {
                continue;
            }
            self.pend_level_irq(irq);
        }
    }

    /// RP2350 SPI0/1 IRQs 31/32 and I2C0/1 IRQs 36/37 are level lines
    /// driven by masked status (RP2350 datasheet interrupt table; pico-sdk `irq.h`).
    fn settle_spi_i2c_irqs(&mut self) {
        if !self.periph.spi0.has_irq_enabled()
            && !self.periph.spi1.has_irq_enabled()
            && !self.periph.i2c0.has_irq_enabled()
            && !self.periph.i2c1.has_irq_enabled()
        {
            return;
        }
        for (irq, asserted) in [
            (31u8, self.periph.spi0.has_pending_interrupt()),
            (32, self.periph.spi1.has_pending_interrupt()),
            (36, self.periph.i2c0.has_pending_interrupt()),
            (37, self.periph.i2c1.has_pending_interrupt()),
        ] {
            if asserted {
                self.pend_level_irq(irq);
            }
        }
    }

    /// ADC_IRQ_FIFO (IRQ 35) follows INTS, the masked FIFO-threshold status.
    fn settle_adc_irqs(&mut self) {
        if self.periph.adc_irq_asserted() {
            self.pend_level_irq(35);
        }
    }

    /// PWM_IRQ_WRAP_0/1 (IRQ 8/9) follow the two IRQ banks' INTS.
    fn settle_pwm_irqs(&mut self) {
        if self.periph.pwm.has_irq_enabled() {
            for (bank, irq) in [(0, 8), (1, 9)] {
                if self.periph.pwm.irq_line(bank) {
                    self.pend_level_irq(irq);
                }
            }
        }
    }

    fn pend_level_irq(&mut self, irq: u8) {
        if self.periph.sysctrl.clocks.off != 0
            && self.periph.sysctrl.clocks.off & gate::irq_endpoint(irq) != 0
        {
            return;
        }
        self.irq_lines[0] |= 1u64 << irq;
        self.irq_lines[1] |= 1u64 << irq;
        if !self.nvic0.is_active(irq) {
            self.nvic0.set_pending(irq);
        }
        if self.core1_running && !self.nvic1.is_active(irq) {
            self.nvic1.set_pending(irq);
        }
    }

    #[cold]
    fn settle_sio_interrupts(&mut self) {
        let sio = &mut self.periph.sio.interrupts;
        if sio.due() > self.current_tick.0 {
            return;
        }
        sio.advance(self.current_tick.0);
        for (i, nvic) in [&mut self.nvic0, &mut self.nvic1].into_iter().enumerate() {
            for (irq, level) in [(26, sio.bell[i] != 0), (29, sio.time >= sio.compare[i])] {
                if level {
                    self.irq_lines[i] |= 1 << irq;
                    if (i == 0 || self.core1_running) && !nvic.is_active(irq) {
                        nvic.set_pending(irq);
                    }
                }
            }
        }
    }

    #[inline(always)]
    fn settle_sio_fifo_irqs(&mut self) {
        // Only a level transition relative to pending needs an NVIC update.
        #[inline(always)]
        fn route(nvic: &mut Nvic, level: bool) {
            let pending = nvic.pending_word(0) & (1 << SIO_IRQ_FIFO) != 0;
            if pending != level && !nvic.is_active(SIO_IRQ_FIFO) {
                if level {
                    nvic.set_pending(SIO_IRQ_FIFO);
                } else {
                    nvic.clear_pending(SIO_IRQ_FIFO);
                }
            }
        }
        let fifo = &self.periph.sio.fifo;
        let mut rx = [fifo.has_rx(0), fifo.has_rx(1)];
        if fifo.errors() {
            rx = [fifo.irq(0), fifo.irq(1)];
        }
        if rx[0] {
            self.irq_lines[0] |= 1 << SIO_IRQ_FIFO;
        }
        if rx[1] {
            self.irq_lines[1] |= 1 << SIO_IRQ_FIFO;
        }
        route(&mut self.nvic0, rx[0]);
        if self.core1_running {
            route(&mut self.nvic1, rx[1]);
        }
    }

    /// Advance one DMA slot at the incremented reference tick.
    fn step_inline_dma(&mut self) -> DmaStepOutcome {
        step_dma_with(
            &mut self.bus,
            &mut self.periph,
            &mut self.dma,
            &mut self.global_monitor,
            self.current_tick,
        )
    }

    /// Sample one TPIU output edge (§3.5.7.3, table 98).
    pub fn sample_trace(&mut self, ctl: bool, data: u32) {
        self.periph.sysctrl.rom.trace.sample(ctl, data);
    }

    /// Assemble the DREQ bitmask from the peripheral FIFO states.
    ///
    /// The UART model covers the UART DREQ lines; PIO extends
    /// the bitmask with the 24 PIO FIFO lines (PIO0/1/2 × {TX,RX} × 4 SMs).
    /// TX DREQ asserts while the TX FIFO has space; RX DREQ while the RX
    /// FIFO has data. This is intentionally NOT gated on `sm_enabled` — a
    /// common pattern (DMA-pre-fill, then enable the SM) requires the TX
    /// DREQ to assert before the consumer is running, matching silicon.
    ///
    #[cfg(test)]
    fn assemble_dreq(&self) -> u64 {
        let mut dreq: u64 = 0;
        // PIO0/1/2 TX (not full) and RX (not empty) — 24 bits at indices 0..23.
        for sm in 0..4u8 {
            if !self.periph.pio0.fifo[sm as usize].tx_full() {
                dreq |= 1u64 << (DREQ_PIO0_TX_SM0 + sm);
            }
            if !self.periph.pio0.fifo[sm as usize].rx_empty() {
                dreq |= 1u64 << (DREQ_PIO0_RX_SM0 + sm);
            }
            if !self.periph.pio1.fifo[sm as usize].tx_full() {
                dreq |= 1u64 << (DREQ_PIO1_TX_SM0 + sm);
            }
            if !self.periph.pio1.fifo[sm as usize].rx_empty() {
                dreq |= 1u64 << (DREQ_PIO1_RX_SM0 + sm);
            }
            if !self.periph.pio2.fifo[sm as usize].tx_full() {
                dreq |= 1u64 << (DREQ_PIO2_TX_SM0 + sm);
            }
            if !self.periph.pio2.fifo[sm as usize].rx_empty() {
                dreq |= 1u64 << (DREQ_PIO2_RX_SM0 + sm);
            }
        }
        if self.periph.uart0.tx_dma_enabled() && self.periph.uart0.tx_space_available() {
            dreq |= 1u64 << DREQ_UART0_TX;
        }
        if self.periph.uart0.rx_dma_enabled() && self.periph.uart0.rx_available() {
            dreq |= 1u64 << DREQ_UART0_RX;
        }
        if self.periph.uart1.tx_dma_enabled() && self.periph.uart1.tx_space_available() {
            dreq |= 1u64 << DREQ_UART1_TX;
        }
        if self.periph.uart1.rx_dma_enabled() && self.periph.uart1.rx_available() {
            dreq |= 1u64 << DREQ_UART1_RX;
        }
        if self.periph.apb_active {
            for treq in [
                DREQ_SPI0_TX,
                DREQ_SPI0_RX,
                DREQ_SPI1_TX,
                DREQ_SPI1_RX,
                DREQ_I2C0_TX,
                DREQ_I2C0_RX,
                DREQ_I2C1_TX,
                DREQ_I2C1_RX,
                DREQ_ADC,
            ] {
                if dreq_asserted(&self.periph, treq) {
                    dreq |= 1u64 << treq;
                }
            }
        }
        for treq in [49, 53, 54, DREQ_XIP_QMITX, DREQ_XIP_QMIRX] {
            if dreq_asserted(&self.periph, treq) {
                dreq |= 1u64 << treq;
            }
        }
        // PWM_WRAP DREQs 32..43 require pulse credits; level assertion would over-transfer.
        // HSTX: FIFO not full, regardless of CSR.EN / expander (DMA may
        // prefill before enabling).
        if self.periph.hstx.dreq() {
            dreq |= 1u64 << DREQ_HSTX;
        }
        dreq
    }

    fn step_hstx(&mut self) {
        let now = self.current_tick;
        let p = &mut self.periph;
        p.refresh_uart_clock_if_due(now.0);
        let before = p.hstx.pad_n();
        for _ in 0..p.sysctrl.clocks.hstx_cycles(now.0) {
            let pio = match p.hstx.coupled_pio() {
                Some(0) => p.pio0.gpio_out(),
                Some(1) => p.pio1.gpio_out(),
                Some(2) => p.pio2.gpio_out(),
                _ => 0,
            };
            p.hstx.step_cycle(now, (pio >> HSTX_FIRST_GPIO) as u8);
        }
        self.gpio_dirty |= p.hstx.pad_n() != before;
    }

    /// Sync the four DMA IRQ lines to the per-core NVIC.
    ///
    /// RP2350 routes DMA_IRQ_0..3 to NVIC IRQ 10/11/12/13 respectively.
    /// (IRQ 2 and 3 are RP2350-only; the RP2040 build only wires 0 and 1.)
    /// Each line is level-asserted while its masked status
    /// `INTS = (INTR | INTF) & INTE` is non-zero.
    ///
    /// Routing is **set-only**: DMA `INTR` is a latching status register that
    /// firmware clears via a W1C write to `INTR`. We therefore never
    /// `clear_pending` here — dropping the NVIC pending bit would race the
    /// firmware's own acknowledge sequence (this matches RP2040's
    /// `settle_dma_irqs`, the canonical pattern for this same DMA IP).
    ///
    /// The DMA IRQ lines are shared by both cores; per-core delivery is
    /// gated by each core's own NVIC enable. While a handler is in flight
    /// (IABR active) we leave that core's line alone, exactly like the
    /// timer / SIO settle paths.
    ///
    /// `has_irq_enabled()` short-circuits the common case (no DMA interrupt
    /// armed) so this stays near-zero-cost on the `step_one` hot path.
    #[inline(always)]
    fn settle_dma_irqs(&mut self) {
        if !self.dma.has_irq_enabled() {
            return;
        }
        let core1_running = self.core1_running;
        // (DMA_IRQ index → NVIC IRQ number, masked status).
        let lines = [
            (10u8, self.dma.ints0()),
            (11u8, self.dma.ints1()),
            (12u8, self.dma.ints2()),
            (13u8, self.dma.ints3()),
        ];
        for (irq, ints) in lines {
            if ints == 0 {
                continue;
            }
            self.irq_lines[0] |= 1u64 << irq;
            self.irq_lines[1] |= 1u64 << irq;
            if !self.nvic0.is_active(irq) {
                self.nvic0.set_pending(irq);
            }
            if core1_running && !self.nvic1.is_active(irq) {
                self.nvic1.set_pending(irq);
            }
        }
    }

    /// Process the side effect of one FIFO write: either feed the boot
    /// protocol (until core1 is launched) or signal the target core's
    /// event register so a WFE-sleeping receiver wakes up.
    fn handle_fifo_event(&mut self, source_core: u32, target_core: u32) {
        // Boot protocol: only intercept core0 → core1 writes while core1
        // is still dormant. Once core1 is running, the message goes
        // straight through to firmware.
        if source_core == 0 && target_core == 1 && !self.core1_running {
            if self.periph.sysctrl.psm.read(4) & (1 << 24) != 0 {
                return;
            }
            if let Some(value) = self.periph.sio.fifo.pop_back_rx(1) {
                // The ROM reply (echo, or 0 on a restart) lands on core0's
                // RX FIFO with a SEV, so SDK-style
                // `multicore_fifo_pop_blocking` (which spins on WFE) makes
                // forward progress. ENTRY is echoed too, then core1 runs.
                match self.boot_protocol.process(value) {
                    BootAction::Reply(reply) => {
                        self.periph.sio.fifo.push_rx(0, reply);
                        self.signal_event(0);
                    }
                    BootAction::Launch { entry, sp, vtor } => {
                        self.periph.sio.fifo.push_rx(0, entry);
                        self.launch_core1(entry, sp, vtor);
                        self.signal_event(0);
                    }
                }
            }
            return;
        }
        // Normal inter-core FIFO traffic: wake the receiver from WFE.
        self.signal_event(target_core);
    }

    /// Arbitrate pending IRQs on the given core; if one can preempt, take
    /// exception entry.
    ///
    /// Without an event (ARMv8-M B2.1.1 RNNDK), WFE needs exception
    /// entry to resume. WFI can wake before dispatch despite PRIMASK.
    fn check_pending_irqs<const CORE: u32>(&mut self) {
        let core_id = CORE;
        // Profile: count every per-core IRQ-arbitration probe, even when
        // it returns early (RISC-V core or no pending IRQ). Mirrors RP2040.
        self.profile.inc_irq_checks();
        let core = if core_id == 0 {
            &mut self.core0
        } else {
            &mut self.core1
        };
        if !matches!(core, CpuCore::Arm(_)) {
            self.check_riscv_interrupt(core_id);
            return;
        }
        let (nvic, scs) = if core_id == 0 {
            (&mut self.nvic0, &mut self.scs0)
        } else {
            (&mut self.nvic1, &mut self.scs1)
        };
        // NMI input (level): the RCP fault output (datasheet §3.6.3,
        // asserted on both cores until warm reset) OR this core's EPPB
        // NMI_MASK-selected raw IRQ lines (§3.2.1). While asserted it
        // re-pends NMI whenever NMI is not active, so ICSR.PENDNMICLR or
        // an NMI return cannot get rid of it. The routed IRQ is not
        // gated away from the NVIC: it pends there as well (inferred from
        // §3.2.1 not saying otherwise; HIL-pending). Approximation: while
        // NMI is active the asserted line does not set PENDNMISET (as a
        // level NVIC IRQ re-pends only on return), so an ICSR read in the
        // NMI handler shows PENDNMISET = 0.
        let nmi_line =
            self.rcp.fault.is_some() || scs.nmi_mask_bits() & self.irq_lines[core_id as usize] != 0;
        if nmi_line && !scs.nmi_pending() && !scs.nmi_active() {
            scs.set_nmi_pending(true);
        }
        if scs.may_be_pending() | nvic.has_pend_edge() | nvic.any_pending_enabled() {
            self.take_pending_exception(core_id);
        }
    }

    /// The rest of [`Self::check_pending_irqs`]: wake-up and exception entry.
    #[inline(never)]
    fn take_pending_exception(&mut self, core_id: u32) {
        let (core, nvic, scs) = if core_id == 0 {
            (&self.core0, &mut self.nvic0, &mut self.scs0)
        } else {
            (&self.core1, &mut self.nvic1, &mut self.scs1)
        };
        let CpuCore::Arm(state) = core else {
            unreachable!("checked by the caller")
        };
        if (nvic.has_pend_edge() || scs.has_pend_edge())
            && scs.take_pend_event(nvic.take_pend_edges())
        {
            self.global_monitor.signal_event(core_id);
            self.wfe_sleeping[core_id as usize] = false;
        }
        if !scs.any_system_exception_pending() {
            scs.note_nothing_pending();
            if !nvic.any_pending_enabled() {
                return;
            }
        }
        if self.wfi_sleeping[core_id as usize]
            && crate::sysexc::has_wfi_wake_event(state, scs, nvic)
        {
            self.wfi_sleeping[core_id as usize] = false;
        }
        let clocks = &self.periph.sysctrl.clocks;
        if clocks.cpu_until > self.current_tick.0
            && clocks.waits_apb(core_id as usize, self.current_tick.0)
        {
            return;
        }
        if self.with_secure_core(core_id, |core| core.take_pending()) == Some(true) {
            self.global_monitor.signal_event(core_id);
            self.wfe_sleeping[core_id as usize] = false;
            self.wfi_sleeping[core_id as usize] = false;
            self.profile.inc_irq_entries();
        }
    }

    /// RCP fault under [`FaultPolicy::Deliver`] (datasheet §3.6.3): the
    /// faulting RCP instruction did not retire; the first fault latches
    /// [`crate::cpu::rcp::Rcp::fault`] and pends NMI on *both* cores (the
    /// two RCP instances are linked). The NMI is taken by the normal
    /// arbitration at the end of the tick. An RCP instruction after the
    /// fault ([`RcpFaultKind::PortStalled`]) holds its core until a warm
    /// reset. The system halts once nothing is left that can reset it.
    ///
    /// [`RcpFaultKind::PortStalled`]: crate::cpu::rcp::RcpFaultKind::PortStalled
    fn deliver_rcp_fault(
        &mut self,
        core_id: u32,
        pc: u32,
        kind: crate::cpu::rcp::RcpFaultKind,
    ) -> bool {
        use crate::cpu::rcp::RcpFaultKind;
        if kind == RcpFaultKind::PortStalled {
            self.rcp.until[core_id as usize] = crate::cpu::rcp::STALLED;
            let stalled = |core: usize| self.rcp.until[core] == crate::cpu::rcp::STALLED;
            let code_runs = !stalled(0) || self.core1_running && !stalled(1);
            if code_runs || self.periph.sysctrl.watchdog.watchdog_deadline() != u64::MAX {
                return true;
            }
            let first = self
                .rcp
                .fault
                .map_or_else(|| "unknown".to_string(), |k| format!("{k:?}"));
            let context = self.fault_context_suffix(core_id);
            self.halted = true;
            self.halt_reason = Some(format!(
                "core{core_id} RCP port stalled: RCP instruction at pc={pc:#010x} after an \
                 RCP fault ({first}); the coprocessor port stalls until reset{context}"
            ));
            return false;
        }
        self.rcp.fault.get_or_insert(kind);
        self.scs0.set_nmi_pending(true);
        self.scs1.set_nmi_pending(true);
        true
    }

    /// Deliver a synchronous fault raised by `core_id`'s last instruction.
    /// Returns `false` (system halted) on lockup.
    fn deliver_sync_fault(&mut self, core_id: u32, cause: crate::sysexc::FaultCause) -> bool {
        let delivered = self.with_secure_core(core_id, |core| core.deliver_sync_fault(cause));
        if delivered.is_some() {
            self.global_monitor.signal_event(core_id);
        }
        delivered.is_some()
    }

    /// Halt the system because a core locked up. The reason string carries
    /// the lockup summary plus the core's CFSR/HFSR so the first fault in
    /// an escalation chain stays visible.
    fn enter_lockup(&mut self, lockup: Lockup) {
        let scs = if lockup.core == 0 {
            &self.scs0
        } else {
            &self.scs1
        };
        self.halted = true;
        self.halt_reason = Some(format!(
            "{lockup} (CFSR={:#010x} HFSR={:#010x}{})",
            scs.cfsr(),
            scs.hfsr(),
            bfar_suffix(scs)
        ));
        self.lockup = Some(lockup);
    }

    #[cold]
    #[inline(never)]
    fn run_until_reference(&mut self, last: Tick, time: Tick) {
        if self.lenient_mmio.is_none() && matches!(self.core0, CpuCore::RiscV(_)) {
            return self.run_hazard3(last, time);
        }
        let mut limit = self.limit_at(last, time);
        let arch = self.arch_sel();
        while self.current_tick < limit && !self.halted && self.arch_sel() == arch {
            if !(self.is_dormant() && self.wait_dormant(limit)) {
                self.step_one();
            }
            limit = self.limit_at(last, time);
        }
    }

    /// Tick at which a run ends that stops at tick `last` or at `time`, at the present clk_sys.
    fn limit_at(&self, last: Tick, time: Tick) -> Tick {
        Tick(last.0.min(self.periph.sysctrl.sys_clock.tick(time.0)))
    }

    // Only stopped clocks with work or a time base need a separate window.
    #[cold]
    fn gated_activity(&self) -> bool {
        let p = &self.periph;
        let off = p.sysctrl.clocks.off;
        off & (gate::TIMER0
            | gate::TIMER1
            | gate::REF_TICKS
            | gate::REF_POWMAN
            | gate::SHA
            | gate::USB
            | gate::SPI0
            | gate::SPI1
            | gate::I2C0
            | gate::I2C1)
            != 0
            || off & gate::WATCHDOG != 0 && p.sysctrl.watchdog.watchdog_deadline() != u64::MAX
            || off & gate::DMA != 0 && self.dma.has_active_channels()
            || off & gate::PWM != 0 && p.pwm.has_any_enabled()
            || off & gate::ADC != 0 && p.adc.next_due().is_some()
            || off & gate::PIO0 != 0 && p.pio0.next_due().is_some()
            || off & gate::PIO1 != 0 && p.pio1.next_due().is_some()
            || off & gate::PIO2 != 0 && p.pio2.next_due().is_some()
            || off & gate::HSTX != 0 && p.hstx.is_active()
            || off & gate::TRNG != 0 && p.sysctrl.rom.trng.collecting()
            || off & gate::REF_OTP != 0 && p.sysctrl.rom.otp.busy()
            || off & gate::UART0 != 0 && p.uart0.next_wire_due() != u64::MAX
            || off & gate::UART1 != 0 && p.uart1.next_wire_due() != u64::MAX
    }

    /// Run until the tick limit or halt.
    ///
    /// Equivalent to calling [`Self::step_one`] until `limit`, but executes
    /// runs of quiet ticks (see `Self::cpu_only_window`) without the full
    /// settle phase. Due PIO steps and GPIO resolution still run per tick.
    /// `step_one` stays the reference path;
    /// `tests/batch_equivalence.rs` checks the two agree tick by tick.
    pub fn run_until(&mut self, limit: Tick) {
        self.run_while(limit, Tick(u64::MAX));
    }

    /// Run until the time has come or halt. The run ends at the first tick at or after it.
    pub fn run_until_time(&mut self, time: Tick) {
        self.run_while(Tick(u64::MAX), time);
    }

    /// Run until `last` or `time`, whichever comes first.
    fn run_while(&mut self, last: Tick, time: Tick) {
        // A reset can connect the cores of the other architecture.
        while self.current_tick < self.limit_at(last, time) && !self.halted {
            if self.lenient_mmio.is_some() || !self.both_arm() {
                self.run_until_reference(last, time);
            } else {
                self.run_arm(last, time);
            }
        }
    }

    fn both_arm(&self) -> bool {
        matches!(
            (&self.core0, &self.core1),
            (CpuCore::Arm(_), CpuCore::Arm(_))
        )
    }

    fn run_arm(&mut self, last: Tick, time: Tick) {
        let mut hz = self.periph.sysctrl.sys_clock.hz();
        let mut limit = self.limit_at(last, time);
        // A nonzero line already refuses a window; inside one, UART MIS can
        // change only at a bounded wire event or at MMIO that breaks it.
        // Direct host writes can assert MIS before the first settle.
        if self.current_tick < limit
            && !self.halted
            && self.irq_lines[0] == 0
            && (self.periph.uart0.has_pending_interrupt()
                || self.periph.uart1.has_pending_interrupt()
                || (self.periph.apb_active && self.periph.apb_irq_asserted()))
        {
            self.step_one();
        }
        // Window-retry backoff, purely a performance knob (step_one is
        // always a correct substitute for a batched tick). After a refused
        // window, or after `SHORT_BATCH_STREAK` consecutive batches that
        // broke within `SHORT_BATCH_TICKS` ticks, take `step_one` for a
        // growing number of ticks before asking again. A short batch skips
        // at most one settle, which does not pay for the window
        // computation, so firmware touching MMIO every couple of ticks
        // (e.g. both cores polling a timer register) would otherwise run
        // slower than plain step_one. The streak tolerates the one
        // misaligned batch that follows a backoff (its first window starts
        // at an arbitrary point of the firmware's loop; the next one starts
        // right after the break and gets the loop's full quiet run).
        let mut backoff = 0u64;
        let mut retry_at = 0u64;
        let mut short_streak = 0u32;
        while self.current_tick < limit && !self.halted && self.both_arm() {
            if self.periph.sysctrl.sys_clock.hz() != hz {
                hz = self.periph.sysctrl.sys_clock.hz();
                limit = self.limit_at(last, time);
                continue;
            }
            if self.is_dormant()
                && (self.wait_dormant(limit) || self.periph.sysctrl.sys_clock.hz() != hz)
            {
                continue;
            }
            if self.periph.sysctrl.clocks.off != 0 && self.gated_activity() {
                if self.step_one()
                    && self.current_tick < limit
                    && !self.is_dormant()
                    && self.periph.sysctrl.clocks.off != 0
                {
                    self.gated_window::<true>(limit);
                }
                continue;
            }
            if self.current_tick.0 >= retry_at {
                // A clock restart has a known duration. Do not extend the
                // window retry backoff past the tick when the core can run.
                if self.restarting() {
                    if !self.step_one() {
                        break;
                    }
                    continue;
                }
                if let Some((end, inline_pio, inline_dma, spi_wired)) = self.cpu_only_window(limit)
                {
                    self.batch_windows += 1;
                    let start = self.current_tick.0;
                    #[cfg(feature = "profile")]
                    if self.periph.pwm.needs_stepping() {
                        self.profile.begin_lazy_pwm_resolves(start);
                    }
                    if self.periph.pwm.has_any_enabled() {
                        self.periph.quiet_pwm = quiet_pwm_masks(&self.periph);
                        self.periph.pwm.begin_lazy(start);
                    } else {
                        self.periph.quiet_pwm = (0, 0);
                    }
                    let pwm = self.periph.quiet_pwm.1 != 0;
                    let alive = if inline_dma && pwm {
                        self.run_cpu_only_ticks::<true, true, true>(end)
                    } else if inline_dma {
                        self.run_cpu_only_ticks::<true, true, false>(end)
                    } else if inline_pio && pwm {
                        self.run_cpu_only_ticks::<true, false, true>(end)
                    } else if inline_pio {
                        self.run_cpu_only_ticks::<true, false, false>(end)
                    } else if pwm {
                        self.run_cpu_only_ticks::<false, false, true>(end)
                    } else {
                        self.run_cpu_only_ticks::<false, false, false>(end)
                    };
                    #[cfg(feature = "profile")]
                    self.profile.end_lazy_pwm_resolves(self.current_tick.0);
                    self.periph.pwm.end_lazy(self.current_tick.0);
                    self.periph.quiet_pwm = (0, 0);
                    if spi_wired {
                        self.sync_spi_pads();
                    }
                    debug_assert!(!self.periph.pwm.is_lazy());
                    let ran = self.current_tick.0 - start;
                    self.batched_ticks += ran;
                    if !alive {
                        // A CPU error halted the system mid-tick (the tick
                        // stays unadvanced, as in step_one).
                        break;
                    }
                    if ran > Self::SHORT_BATCH_TICKS || self.current_tick >= end {
                        // Long enough, or ended by the window bound rather
                        // than by a break.
                        short_streak = 0;
                        backoff = 0;
                        continue;
                    }
                    short_streak += 1;
                    if short_streak < Self::SHORT_BATCH_STREAK {
                        continue;
                    }
                }
                short_streak = 0;
                backoff = (backoff * 2).clamp(1, Self::MAX_WINDOW_BACKOFF);
                retry_at = self.current_tick.0.saturating_add(backoff);
                continue;
            }
            if !self.step_one() {
                break;
            }
        }
    }

    /// Upper bound (ticks) of the window-retry backoff in `run_until`.
    const MAX_WINDOW_BACKOFF: u64 = 64;

    /// A batch that broke within this many ticks (the breaking tick
    /// included) counts as short for the `run_until` backoff.
    const SHORT_BATCH_TICKS: u64 = 2;

    /// Consecutive short batches that arm the `run_until` backoff.
    const SHORT_BATCH_STREAK: u32 = 2;

    /// Execute ticks `current_tick..end` with CPUs, DMA and optional PIO.
    /// `PWM` (some PWM pad is driven in this window) is a const so PWM-free
    /// windows run instantiations with no PWM code; sharing one body moved
    /// the fused loops' codegen in both directions (dualcore_idle +3.9%,
    /// pio_blink -7.4% Ir/tick), with no per-tick work behind either.
    /// DMA runs after both cores at the incremented tick. A routed MMIO
    /// access or enabled completion IRQ finishes the rest of that tick's
    /// settle and ends the window. Due PIO steps and GPIO resolution run
    /// inline when enabled.
    ///
    /// Independent block chains may run in either order. Other dual-core
    /// work stays in lockstep. Every tick runs
    /// core 0's instruction, then core 1's, exactly as `step_one` does
    /// (SEV / WFE / FIFO events handled right after each instruction, so
    /// core 0's SEV wakes core 1 on the same tick and core 1's wakes core
    /// 0 on the next). `batch_break` is per instruction (`step_core`
    /// clears it on entry), so it is OR-ed over the tick: a break by
    /// either core still runs core 1's instruction before settling, as in
    /// `step_one`. Sleeping cores loop per tick when PIO or DMA runs. Returns
    /// `false` if a CPU error halted the system.
    #[inline(always)]
    fn run_cpu_only_ticks<const INLINE_PIO: bool, const INLINE_DMA: bool, const PWM: bool>(
        &mut self,
        end: Tick,
    ) -> bool {
        // Core 1 can only be launched (or reset) by MMIO, which ends the
        // batch, so its run state is fixed across the quiet ticks.
        let core1_running = self.core1_running;
        while self.current_tick < end {
            // A peer event can withdraw sleep inside this window.
            if core1_running && self.restarting() {
                return true;
            }
            debug_assert_eq!(
                core1_running, self.core1_running,
                "core 1 run state changed inside a CPU-only batch"
            );
            // WFI / WFE retire without setting `batch_break`, so a core can
            // fall asleep after a fused loop returned. Re-check every tick:
            // a window may span the whole remaining virtual time, and a
            // sleeper would otherwise run no-op `step_core`s to its end.
            if self.is_asleep(0) && (!core1_running || self.is_asleep(1)) {
                if INLINE_PIO || INLINE_DMA {
                    self.profile.inc_total_steps();
                    self.current_tick = Tick(self.current_tick.0 + 1);
                    if INLINE_DMA && self.dma.has_active_channels() && self.step_inline_dma().escape
                    {
                        self.batch_break = true;
                        self.batch_exits += 1;
                        self.settle_tick();
                        return true;
                    }
                    if INLINE_PIO {
                        self.step_due_pio_and_settle_gpio();
                    }
                    self.count_quiet_tick_probes(core1_running);
                    continue;
                }
                // Every running core sleeps and nothing inside the window can
                // wake one: an actionable NVIC pending bit / system exception /
                // IRQ line is excluded by the window (and so is every deadline
                // that could raise one), SEV needs an awake core, and FIFO
                // events need MMIO. A sleeping core's `step_core` does nothing,
                // so skip to the window end in O(1). Each skipped tick adds one
                // total step, one timer settle and one IRQ check per running
                // core (`count_quiet_tick_probes`). The tick-end paths that can
                // precede this check (fused tails and the generic tick end)
                // resolve GPIO, so no re-resolve is pending here.
                debug_assert!(!self.gpio_dirty);
                self.skip_sleep(end, core1_running);
                return true;
            }
            if !core1_running && !self.is_asleep(0) && self.arm_thumb_state(0) {
                let alive = if !PWM && !INLINE_DMA {
                    if self.poll_ff_armed {
                        self.run_single_quiet::<INLINE_PIO, false, true, true, false>(0, end)
                    } else {
                        self.run_single_quiet::<INLINE_PIO, false, true, false, false>(0, end)
                    }
                } else {
                    self.run_single_quiet::<INLINE_PIO, INLINE_DMA, false, false, PWM>(0, end)
                };
                if !alive {
                    return false;
                }
                if self.batch_break {
                    return true;
                }
                continue;
            }
            if core1_running
                && matches!(self.core0, CpuCore::Arm(_))
                && matches!(self.core1, CpuCore::Arm(_))
                && (!self.is_asleep(0) || !self.is_asleep(1))
                && (self.is_asleep(0) || self.arm_thumb_state(0))
                && (self.is_asleep(1) || self.arm_thumb_state(1))
            {
                // Both cores' IRQ, exception and SysTick barriers bound the window.
                // DMA lag stops before an IRQ, and SEV/FIFO exits preserve slot
                // order: only CPU0 can wake its peer in time for this tick.
                let alive = if self.is_asleep(0) {
                    self.run_single_quiet::<INLINE_PIO, INLINE_DMA, false, false, PWM>(1, end)
                } else if self.is_asleep(1) {
                    self.run_single_quiet::<INLINE_PIO, INLINE_DMA, false, false, PWM>(0, end)
                } else if INLINE_DMA {
                    self.run_dual_quiet::<true, PWM>(end, INLINE_PIO)
                } else {
                    self.run_dual_quantum::<PWM>(end, INLINE_PIO)
                };
                if !alive {
                    return false;
                }
                if self.batch_break {
                    return true;
                }
                continue;
            }
            self.profile.inc_total_steps();
            if !self.step_core::<0>() {
                return false;
            }
            let mut brk = self.batch_break;
            // Read the run state after core 0's instruction: a core 0 SIO
            // FIFO write can launch core 1 in this very instruction (that
            // write is MMIO, so `brk` is already set), and step_one then
            // executes core 1 before settling the tick.
            if self.core1_running {
                if !self.step_core::<1>() {
                    return false;
                }
                brk |= self.batch_break;
            }
            self.current_tick = Tick(self.current_tick.0 + 1);
            if brk {
                self.batch_exits += 1;
                return self.finish_break_tick();
            }
            if INLINE_DMA && self.dma.has_active_channels() && self.step_inline_dma().escape {
                self.batch_break = true;
                self.batch_exits += 1;
                self.settle_tick();
                return true;
            }
            if INLINE_PIO {
                self.step_due_pio_and_settle_gpio();
            } else if self.gpio_dirty {
                // A FIFO-local full-word TXF write can occur in a dual-core
                // CPU-only window too. Keep its ordinary tick-end resolve.
                #[cfg(debug_assertions)]
                if PWM {
                    debug_assert_quiet_pwm(&self.periph, self.current_tick.0);
                }
                resolve_gpio_quiet::<PWM>(
                    &self.periph,
                    &mut self.resolved_gpio,
                    &mut self.resolved_gpio_hi,
                    &mut self.profile,
                );
                self.gpio_dirty = false;
            }
            self.count_quiet_tick_probes(core1_running);
        }
        true
    }
}

/// Minimum window ticks left for a fast-forward attempt.
const POLL_FF_MIN_TICKS: u64 = 16;
// A lap read offset is below `POLL_LAP_MAX`, so the first read is inside the window.
const _: () = assert!(POLL_LAP_MAX <= POLL_FF_MIN_TICKS);

/// Each lap reads once at its start. The last read must precede the
/// register change and the last instruction must fit inside the window.
#[inline(always)]
fn poll_span(t: u64, end: u64, change: u64, period: u64) -> u64 {
    let by_read = (change - 1 - t) / period + 1;
    let by_end = (end - t) / period;
    by_read.min(by_end) * period
}

#[inline(always)]
fn account_poll(profile: &mut ProfileCounters, skipped: u64) {
    profile.add_total_steps(skipped);
    profile.add_cpu_steps(skipped);
    profile.add_timer_settles(skipped);
    profile.add_irq_checks(skipped);
}

/// Fast-forward core 0 over a proven polling lap. Called at a tick boundary
/// of the fused loop (all tails up to `h` have run). On success the CPU is
/// left in `lap.pre_read` at a tick whose read has not executed yet, so the
/// next real instruction is that read against the real bus.
#[cold]
#[inline(never)]
fn poll_fast_forward(
    state: &mut CpuState,
    cache: &mut DecodeCache,
    cpu_bus: &mut MpuCheckedBus<'_, QuietBus<'_>>,
    resolved_gpio: &mut GpioState,
    resolved_gpio_hi: &mut GpioState,
    profile: &mut ProfileCounters,
    next_pio: &mut u64,
    quiet_gpio: &mut Option<QuietGpioResolve>,
    h: Tick,
    end: Tick,
    privileged: bool,
    negative: bool,
    backoff: &mut PollFfBackoff,
    memo: &mut Option<Box<PollLapMemo>>,
) -> Option<Tick> {
    // The active-DMA check is defence in depth: the inline-DMA instantiation
    // never calls this helper, and a DMA write could change the polled FIFO.
    if end.0 - h.0 < POLL_FF_MIN_TICKS || cpu_bus.inner().dma.has_active_channels() {
        return None;
    }
    // The proof applies no rule outside the MPU. The read is checked below.
    let bus = cpu_bus.inner();
    if restriction(privileged, bus.local.scs, bus.periph) == Restriction::All {
        return None;
    }
    if state.pc() == backoff.pc && backoff.skip > 0 {
        backoff.skip -= 1;
        return None;
    }
    // A memo hit is exact: each lap instruction is a function of the CPU
    // state, the fetched code, the MPU policy and the one PIO read value.
    // CpuState equality covers privilege/mode/IT/FP regs, and the probe
    // rejects memory and system-register accesses in the lap. The read value
    // is not keyed: instructions before the read do not depend on it, and
    // `poll_value` below rechecks it at the first read before skipping.
    let hit = memo.as_ref().is_some_and(|m| {
        m.matches(
            state,
            privileged,
            negative,
            cpu_bus.mpu(),
            cpu_bus.inner().bus,
        )
    });
    let (lap, fresh) = if hit {
        (memo.as_ref().unwrap().lap.clone(), None)
    } else {
        let Some((lap, code)) = prove_poll_lap(
            state,
            cache,
            &*cpu_bus.inner().bus,
            cpu_bus.inner().periph,
            cpu_bus.mpu(),
            privileged,
            negative,
        ) else {
            if backoff.pc == state.pc() {
                backoff.backoff = (backoff.backoff * 2).clamp(1, 64);
            } else {
                backoff.pc = state.pc();
                backoff.backoff = 1;
            }
            backoff.skip = backoff.backoff;
            return None;
        };
        (lap, Some(code))
    };
    if let Some(code) = fresh {
        *memo = Some(Box::new(PollLapMemo {
            entry: state.clone(),
            privileged,
            negative,
            mpu: cpu_bus.mpu().enabled().then(|| cpu_bus.mpu().clone()),
            code,
            lap: lap.clone(),
        }));
    }
    backoff.pc = u32::MAX;
    if !cpu_bus.allows(&(), lap.addr, lap.width, crate::mpu::Access::Read) {
        return None;
    }
    let bus = cpu_bus.inner();
    if lap.addr & !3 == SIO_BASE + GPIO_IN
        && (!bus.periph.sysctrl.syscfg.inputs.settled(h.0)
            || fabric_non_secure(bus.periph, bus.effects, &bus.local, lap.addr))
    {
        return None;
    }
    debug_assert!(!cpu_bus.inner().effects.gpio_dirty);
    debug_assert!(
        quiet_gpio.is_none() && *next_pio == u64::MAX
            || *next_pio == pio_next_due(cpu_bus.inner().periph)
    );

    // `end - h >= POLL_FF_MIN_TICKS > read_offset`, so `t < end`; compare
    // through `end - t` so a tick near `u64::MAX` cannot overflow.
    let mut t = h.0 + lap.read_offset;
    if lap.period > end.0 - t {
        return None;
    }
    let mut cur;
    let mut tails = 0u64;
    let mut dma_unused = u64::MAX;
    loop {
        while *next_pio <= t {
            // Not inside `debug_assert!`: the tail must run in release too.
            let next_pio_before = *next_pio;
            let escaped = quiet_tick_tail::<false, false, _>(
                cpu_bus.inner_mut(),
                Tick(*next_pio),
                true,
                resolved_gpio,
                resolved_gpio_hi,
                profile,
                next_pio,
                quiet_gpio,
                &mut dma_unused,
            );
            debug_assert!(
                *next_pio > next_pio_before,
                "quiet PIO tail did not advance next_pio"
            );
            debug_assert!(!escaped);
            tails += 1;
        }
        cur = t;
        if poll_value(cpu_bus.inner().periph, lap.addr, lap.width) != Some(lap.value) {
            break;
        }
        if lap.period > end.0 - t {
            break;
        }
        // Every read at a tick below `next_pio` sees the same PIO state,
        // so skip those laps at once; the following read is checked above.
        t += poll_span(t, end.0, *next_pio, lap.period);
    }
    let skipped = cur - h.0;
    if skipped == 0 {
        debug_assert_eq!(tails, 0);
        return None;
    }
    *state = lap.pre_read;
    account_poll(profile, skipped);
    Some(Tick(cur))
}

impl Rp2350System {
    /// Run one awake core with one checked bus until an instruction needs the shared tail.
    ///
    /// `INLINE_DMA` (only with `INLINE_PIO`) adds the DMA slot to the inline
    /// tail. Separate instantiations keep DMA tests out of PIO-only loops.
    /// `SINGLE_CORE` keeps core 0 fixed for CPU-only and polling windows.
    /// DMA and PWM windows share their loops with either awake core.
    /// `POLL_FF` adds the polling fast-forward call site only to windows
    /// re-entered after an unarmed window saw a pollable PIO read; the
    /// arming exit leaves that same window at a tick boundary.
    #[inline(never)]
    fn run_single_quiet<
        const INLINE_PIO: bool,
        const INLINE_DMA: bool,
        const SINGLE_CORE: bool,
        const POLL_FF: bool,
        const PWM: bool,
    >(
        &mut self,
        core_id: usize,
        end: Tick,
    ) -> bool {
        debug_assert!(!SINGLE_CORE || (core_id == 0 && !self.core1_running && !PWM && !INLINE_DMA));
        debug_assert!(!POLL_FF || SINGLE_CORE);
        let core_id = if SINGLE_CORE { 0 } else { core_id };
        let arm_poll = SINGLE_CORE && INLINE_PIO && !POLL_FF;
        // A sleeping peer still contributes an IRQ probe on every settled tick.
        let dual = !SINGLE_CORE && self.core1_running;
        let irq_probes = 1 + u64::from(dual);
        self.quiet_loop_entries += 1;
        self.batch_break = false;
        let (tick, slow, effects, fused_ticks, dma_escaped) = {
            let (core, nvic, scs, mpu) = if core_id == 0 {
                (
                    &mut self.core0,
                    &mut self.nvic0,
                    &mut self.scs0,
                    &mut self.mpu0,
                )
            } else {
                (
                    &mut self.core1,
                    &mut self.nvic1,
                    &mut self.scs1,
                    &mut self.mpu1,
                )
            };
            let CpuCore::Arm(state) = core else {
                unreachable!("checked above")
            };
            let mut effects = BusEffects {
                gpio_dirty: self.gpio_dirty,
                ..BusEffects::default()
            };
            // `run_cpu_only_ticks` enters with EPSR.T = 1, and no
            // retiring instruction clears it (interworking targets with
            // bit 0 clear fault first), so the fused path does not test it.
            debug_assert!(state.epsr_t);
            let privileged = crate::cpu::coproc::is_privileged(state);
            let negative = mpu_negative_priority(mpu, state, scs);
            let restriction = restriction(privileged, scs, &self.periph);
            let irq_mask = crate::sysexc::icsr_mask_of(state);
            let expected = QuietExpected {
                mode: state.mode(),
                privileged,
                negative,
                irq_mask,
                identity: None,
            };
            let sys_bus = QuietBus {
                bus: &mut self.bus,
                periph: &mut self.periph,
                dma: &mut self.dma,
                monitor: &mut self.global_monitor,
                tick: self.current_tick,
                local: CoreBusBinding {
                    arm_privileged: Some(privileged),
                    nvic,
                    scs,
                    irq_mask,
                    core_id: core_id as u32,
                },
                effects: &mut effects,
            };
            let mut ports = CoprocPorts {
                rcp: Some(RcpPort {
                    rcp: &mut self.rcp,
                    core_id,
                }),
            };
            let mut cpu_bus = MpuCheckedBus::from_policies(
                sys_bus,
                MpuPolicy::new(mpu, privileged, negative, restriction),
            );
            let mut tick = self.current_tick;
            let mut fused_ticks = 0u64;
            let mut slow = None;
            let mut dma_escaped = false;
            let mut next_pio = if INLINE_PIO {
                pio_next_due(cpu_bus.inner().periph)
            } else {
                u64::MAX
            };
            // DMA runs at the incremented tick, so its first slot is tick + 1.
            let inline_dma = INLINE_PIO && INLINE_DMA;
            let mut batch_dma_next = u64::MAX;
            if inline_dma {
                batch_dma_next = tick.0 + 1;
                next_pio = next_pio.min(tick.0 + 1);
            }
            let mut quiet_gpio = INLINE_PIO.then(|| {
                QuietGpioResolve::new::<PWM>(
                    cpu_bus.inner().periph,
                    #[cfg(debug_assertions)]
                    tick.0,
                )
            });
            let mut window = crate::cpu::fetch_window::CachedFetchWindow::EMPTY;
            // Once a VFP instruction retires, CP10 permits this core, LSPACT
            // is clear, and both FP active bits are set or ASPEN is clear. SCS writes,
            // exceptions, privilege changes and lazy saves exit this loop;
            // the fact is discarded at each new loop entry.
            let mut fused = crate::cpu::execute::FusedState::new();
            let probe = &mut self.chain_probes[core_id];
            let mut chunk_end = Tick(tick.0.saturating_add(probe.countdown));
            'chunks: while tick < end {
                // Without PIO a poll is found here, so the loop below carries no check.
                if SINGLE_CORE && !INLINE_PIO && !POLL_FF && cpu_bus.inner().effects.poll_hint {
                    break 'chunks;
                }
                if tick >= chunk_end {
                    let mut budget = end.0 - tick.0;
                    let mut lag = None;
                    if inline_dma && cpu_bus.inner().dma.has_active_channels() {
                        let before_slot =
                            chain_deadline(cpu_bus.inner().periph, end.0, next_pio, batch_dma_next)
                                - tick.0;
                        budget = before_slot;
                        if !self.dma_blocked_write.is_some_and(|(channel, addr)| {
                            cpu_bus.inner().dma.busy_writes_to_fixed_addr(channel, addr)
                        }) {
                            self.dma_blocked_write = None;
                            let (ticks, writes) = dma_horizon(
                                cpu_bus.inner(),
                                end.0 - tick.0,
                                &mut self.dma_blocked_write,
                            );
                            if ticks > before_slot {
                                budget = ticks;
                                lag = Some((writes, before_slot));
                            }
                        }
                    }
                    if budget <= MIN_CHAIN_BUDGET {
                        chunk_end = Tick(tick.0.saturating_add(probe.short_chunk(budget)));
                    } else {
                        let (retired, result) = probe.run_chunk::<INLINE_DMA, _, _>(
                            &mut self.block_cache,
                            &mut window,
                            state,
                            &mut cpu_bus,
                            &mut ports,
                            &mut fused,
                            &expected,
                            &mut self.profile,
                            &mut self.block_ticks,
                            irq_probes,
                            budget,
                            lag,
                        );
                        tick = Tick(tick.0 + retired);
                        fused_ticks += retired;
                        cpu_bus.inner_mut().tick = tick;
                        if INLINE_PIO && next_pio <= tick.0 {
                            // finish_quiet_exit owns the faulting or exiting instruction's tick.
                            (next_pio, quiet_gpio) = catch_up_pio::<INLINE_DMA, PWM, _>(
                                cpu_bus.inner_mut(),
                                tick,
                                next_pio,
                                &mut batch_dma_next,
                                quiet_gpio,
                                &mut self.resolved_gpio,
                                &mut self.resolved_gpio_hi,
                                &mut self.profile,
                            );
                        }
                        chunk_end = match result {
                            Ok(chunk) => Tick(tick.0.saturating_add(chunk)),
                            Err(exit) => {
                                fused_ticks += 1;
                                slow = Some(exit);
                                break 'chunks;
                            }
                        };
                    }
                }
                // Only clip execution. Short windows must not advance the probe deadline.
                let chunk_end = chunk_end.min(end);
                while tick < chunk_end {
                    if INLINE_PIO {
                        debug_assert_eq!(
                            next_pio,
                            if INLINE_DMA {
                                pio_next_due(cpu_bus.inner().periph).min(batch_dma_next)
                            } else {
                                pio_next_due(cpu_bus.inner().periph)
                            }
                        );
                    }
                    self.profile.inc_total_steps();
                    cpu_bus.inner_mut().tick = tick;
                    let result = quiet_step(
                        state,
                        &mut cpu_bus,
                        &(),
                        &mut ports,
                        &mut self.decode_cache,
                        &mut window,
                        &mut fused,
                        &mut self.profile,
                        &expected,
                    );
                    fused_ticks += 1;
                    if let Some(exit) = result {
                        slow = Some(exit);
                        break 'chunks;
                    }
                    tick = Tick(tick.0 + 1);
                    if quiet_tick_tail::<INLINE_DMA, PWM, _>(
                        cpu_bus.inner_mut(),
                        tick,
                        INLINE_PIO,
                        &mut self.resolved_gpio,
                        &mut self.resolved_gpio_hi,
                        &mut self.profile,
                        &mut next_pio,
                        &mut quiet_gpio,
                        &mut batch_dma_next,
                    ) {
                        dma_escaped = true;
                        break 'chunks;
                    }
                    // settle_tick's probes; a DMA escape above counts them there.
                    self.profile.inc_timer_settles();
                    self.profile.add_irq_checks(irq_probes);
                    // Polling fast-forward (DESIGN.md §12.1) lives only in
                    // PIO-only instantiations: a call site costs the loop even
                    // when no firmware polls, and DMA could change the polled
                    // FIFO. The unarmed window leaves at the first complete
                    // tick that saw a pollable PIO read. No slow exit and no
                    // settle: the post-loop write-back (gpio_dirty/effects) is
                    // the same as at `tick == end`, and `run_cpu_only_ticks`
                    // re-reads `poll_ff_armed` and re-enters with POLL_FF=true in
                    // this SAME window. Everything bound at loop entry (fetch
                    // window, FusedState, QuietGpioResolve, next_pio) is
                    // recomputed on re-entry. Both guards are compile-time
                    // false where they do not apply.
                    if arm_poll && cpu_bus.inner().effects.poll_hint {
                        break 'chunks;
                    }
                    if POLL_FF && cpu_bus.inner().effects.poll_hint {
                        cpu_bus.inner_mut().effects.poll_hint = false;
                        // Only the polling copies may escape the per-tick loop.
                        let mut poll_next = if INLINE_PIO { next_pio } else { u64::MAX };
                        let mut poll_gpio = quiet_gpio;
                        let advanced = poll_fast_forward(
                            state,
                            &mut self.decode_cache,
                            &mut cpu_bus,
                            &mut self.resolved_gpio,
                            &mut self.resolved_gpio_hi,
                            &mut self.profile,
                            &mut poll_next,
                            &mut poll_gpio,
                            tick,
                            end,
                            privileged,
                            negative,
                            &mut self.poll_ff_backoff,
                            &mut self.poll_lap_cache,
                        );
                        if INLINE_PIO {
                            next_pio = poll_next;
                            quiet_gpio = poll_gpio;
                        }
                        if let Some(new_tick) = advanced {
                            let skipped = new_tick.0 - tick.0;
                            fused_ticks += skipped;
                            self.poll_ff_ticks += skipped;
                            tick = new_tick;
                        }
                    }
                }
            }
            probe.countdown = chunk_end.0.saturating_sub(tick.0);
            let _ = cpu_bus.into_inner();
            (tick, slow, effects, fused_ticks, dma_escaped)
        };
        // Arm on the early exit above (or at the end of an unarmed window).
        // `run_cpu_only_ticks` re-reads the flag on its next iteration, so
        // this continues the same window with the POLL_FF instantiation.
        // Both instantiations produce the same CPU and peripheral state.
        if SINGLE_CORE && !POLL_FF && effects.poll_hint {
            self.poll_ff_armed = true;
        }
        if dual {
            self.fused_dual_ticks += fused_ticks;
        } else {
            self.fused_ticks += fused_ticks;
        }
        self.current_tick = tick;
        if INLINE_PIO {
            self.gpio_dirty = effects.gpio_dirty;
        }
        if INLINE_DMA && dma_escaped {
            self.batch_break = true;
            self.batch_exits += 1;
            self.settle_tick();
            return true;
        }
        if let Some(exit) = slow {
            return self.finish_quiet_exit::<INLINE_DMA>(dual, core_id, exit, effects, INLINE_PIO);
        }
        true
    }

    /// Run CPU0 then CPU1 with one bus; the context type `CoreCtx<CORE>`
    /// selects each core's bindings, so there is no per-core swap. Core-local
    /// bindings must stay distinct while both cores share one ordered stream
    /// of bus effects within each tick. Sleeping cores are skipped; exit
    /// instructions finish outside the bus borrow, preserving same-tick order.
    #[inline(never)]
    fn run_dual_quiet<const INLINE_DMA: bool, const PWM: bool>(
        &mut self,
        end: Tick,
        inline_pio: bool,
    ) -> bool {
        self.quiet_loop_entries += 1;
        let awake0 = !self.is_asleep(0);
        let awake1 = !self.is_asleep(1);
        self.batch_break = false;
        let (tick, slow, effects, fused_ticks, dma_escaped) = {
            let (CpuCore::Arm(state0), CpuCore::Arm(state1)) = (&mut self.core0, &mut self.core1)
            else {
                unreachable!("checked above")
            };
            let mut effects = BusEffects {
                gpio_dirty: self.gpio_dirty,
                ..BusEffects::default()
            };
            let states = [state0, state1];
            let privileged = states
                .each_ref()
                .map(|s| crate::cpu::coproc::is_privileged(s));
            let negative = [
                mpu_negative_priority(&self.mpu0, states[0], &self.scs0),
                mpu_negative_priority(&self.mpu1, states[1], &self.scs1),
            ];
            let restrictions = [
                restriction(privileged[0], &self.scs0, &self.periph),
                restriction(privileged[1], &self.scs1, &self.periph),
            ];
            let irq_masks = states.each_ref().map(|s| crate::sysexc::icsr_mask_of(s));
            let identities = [
                (
                    0,
                    &self.nvic0 as *const Nvic,
                    &self.scs0 as *const Scs,
                    &self.mpu0 as *const Mpu,
                ),
                (
                    1,
                    &self.nvic1 as *const Nvic,
                    &self.scs1 as *const Scs,
                    &self.mpu1 as *const Mpu,
                ),
            ];
            let expected = std::array::from_fn::<_, 2, _>(|core| QuietExpected {
                mode: states[core].mode(),
                privileged: privileged[core],
                negative: negative[core],
                irq_mask: irq_masks[core],
                identity: Some(identities[core]),
            });
            let [state0, state1] = states;
            let sys_bus = QuietBus {
                bus: &mut self.bus,
                periph: &mut self.periph,
                dma: &mut self.dma,
                local: [
                    CoreBusBinding {
                        arm_privileged: Some(privileged[0]),
                        nvic: &mut self.nvic0,
                        scs: &mut self.scs0,
                        irq_mask: irq_masks[0],
                        core_id: 0,
                    },
                    CoreBusBinding {
                        arm_privileged: Some(privileged[1]),
                        nvic: &mut self.nvic1,
                        scs: &mut self.scs1,
                        irq_mask: irq_masks[1],
                        core_id: 1,
                    },
                ],
                monitor: &mut self.global_monitor,
                tick: self.current_tick,
                effects: &mut effects,
            };
            let mut cpu_bus = MpuCheckedBus::from_policies(
                sys_bus,
                [
                    MpuPolicy::new(&mut self.mpu0, privileged[0], negative[0], restrictions[0]),
                    MpuPolicy::new(&mut self.mpu1, privileged[1], negative[1], restrictions[1]),
                ],
            );
            let mut ports = CoprocPorts {
                rcp: Some(RcpPort {
                    rcp: &mut self.rcp,
                    core_id: 0,
                }),
            };
            let mut tick = self.current_tick;
            let mut fused_ticks = 0u64;
            let mut slow = None;
            let mut dma_escaped = false;
            let mut next_pio = if inline_pio {
                pio_next_due(cpu_bus.inner().periph)
            } else {
                u64::MAX
            };
            // DMA runs at the incremented tick, so its first slot is tick + 1.
            let inline_dma = inline_pio && INLINE_DMA;
            let mut batch_dma_next = u64::MAX;
            if inline_dma {
                batch_dma_next = tick.0 + 1;
                next_pio = next_pio.min(tick.0 + 1);
            }
            let mut quiet_gpio = inline_pio.then(|| {
                QuietGpioResolve::new::<PWM>(
                    cpu_bus.inner().periph,
                    #[cfg(debug_assertions)]
                    tick.0,
                )
            });
            let mut windows = [crate::cpu::fetch_window::CachedFetchWindow::EMPTY; 2];
            // Each core has an independent fact, discarded at loop exit.
            let mut fused = [
                crate::cpu::execute::FusedState::new(),
                crate::cpu::execute::FusedState::new(),
            ];
            debug_assert!(!awake0 || state0.epsr_t);
            debug_assert!(!awake1 || state1.epsr_t);
            while tick < end {
                if inline_pio {
                    debug_assert_eq!(
                        next_pio,
                        if INLINE_DMA {
                            pio_next_due(cpu_bus.inner().periph).min(batch_dma_next)
                        } else {
                            pio_next_due(cpu_bus.inner().periph)
                        }
                    );
                }
                self.profile.inc_total_steps();
                cpu_bus.inner_mut().tick = tick;
                fused_ticks += 1;
                if awake0
                    && let Some((result, pc_before, it_before)) = quiet_step(
                        state0,
                        &mut cpu_bus,
                        &CoreCtx::<0>,
                        &mut ports,
                        &mut self.decode_cache,
                        &mut windows[0],
                        &mut fused[0],
                        &mut self.profile,
                        &expected[0],
                    )
                {
                    slow = Some((0, result, pc_before, it_before));
                    break;
                }
                if awake1
                    && let Some((result, pc_before, it_before)) = quiet_step(
                        state1,
                        &mut cpu_bus,
                        &CoreCtx::<1>,
                        &mut ports,
                        &mut self.decode_cache,
                        &mut windows[1],
                        &mut fused[1],
                        &mut self.profile,
                        &expected[1],
                    )
                {
                    slow = Some((1, result, pc_before, it_before));
                    break;
                }
                tick = Tick(tick.0 + 1);
                if quiet_tick_tail::<INLINE_DMA, PWM, _>(
                    cpu_bus.inner_mut(),
                    tick,
                    inline_pio,
                    &mut self.resolved_gpio,
                    &mut self.resolved_gpio_hi,
                    &mut self.profile,
                    &mut next_pio,
                    &mut quiet_gpio,
                    &mut batch_dma_next,
                ) {
                    dma_escaped = true;
                    break;
                }
                // settle_tick's probes; a DMA escape above counts them there.
                self.profile.inc_irq_checks();
                self.profile.inc_timer_settles();
                self.profile.inc_irq_checks();
            }
            (tick, slow, effects, fused_ticks, dma_escaped)
        };
        self.fused_dual_ticks += fused_ticks;
        self.current_tick = tick;
        if inline_pio {
            self.gpio_dirty = effects.gpio_dirty;
        }
        if INLINE_DMA && dma_escaped {
            self.batch_break = true;
            self.batch_exits += 1;
            self.settle_tick();
            return true;
        }
        if let Some((core, result, pc_before, it_before)) = slow {
            return self.finish_quiet_exit::<INLINE_DMA>(
                true,
                core,
                (result, pc_before, it_before),
                effects,
                inline_pio,
            );
        }
        true
    }

    /// Finish an exit exactly once, preserving CPU0 then CPU1 and halt ordering.
    #[inline(always)]
    fn finish_quiet_exit<const INLINE_DMA: bool>(
        &mut self,
        dual: bool,
        core: usize,
        exit: QuietExit,
        effects: BusEffects,
        inline_pio: bool,
    ) -> bool {
        let (result, pc_before, it_before) = exit;
        self.batch_exits += 1;
        // The checked bus is gone; transfer its instruction effects to the tail.
        if !self.finish_core_step_full(core as u32, result, effects, pc_before, it_before) {
            return false;
        }
        let mut brk = self.batch_break;
        // CPU0 can wake CPU1 through SEV or FIFO on this very tick.
        // CPU1 exits must never execute CPU0 a second time.
        if core == 0 && self.core1_running {
            if !self.step_core::<1>() {
                return false;
            }
            brk |= self.batch_break;
        }
        self.current_tick = Tick(self.current_tick.0 + 1);
        if brk {
            self.batch_break = true;
            return self.finish_break_tick();
        }
        if INLINE_DMA && self.dma.has_active_channels() && self.step_inline_dma().escape {
            self.batch_break = true;
            self.settle_tick();
            return true;
        }
        if inline_pio {
            self.step_due_pio_and_settle_gpio();
        } else if dual && self.gpio_dirty {
            // CPU0 may have made a quiet TXF store before CPU1 exits (or
            // CPU1 may store after CPU0 exits). Retain the single-core tail's
            // original operations: its local stores settle in quiet_tick_tail;
            // MMIO, faults and exception returns take settle_tick above.
            resolve_gpio_with(
                &self.periph,
                &mut self.resolved_gpio,
                &mut self.resolved_gpio_hi,
                &mut self.profile,
            );
            self.gpio_dirty = false;
        }
        self.count_quiet_tick_probes(dual);
        true
    }

    /// Whether core `core_id` is an ARM core with EPSR.T = 1. The fused
    /// loops do not test EPSR.T per instruction; a core with T = 0 (its next
    /// instruction faults INVSTATE) takes the per-tick `step_core` path.
    #[inline(always)]
    fn arm_thumb_state(&self, core_id: usize) -> bool {
        let core = if core_id == 0 {
            &self.core0
        } else {
            &self.core1
        };
        matches!(core, CpuCore::Arm(state) if state.epsr_t)
    }

    /// Whether `core_id` sleeps in WFE or WFI (its `step_core` is a no-op).
    #[inline(always)]
    fn is_asleep(&self, core_id: usize) -> bool {
        self.wfe_sleeping[core_id] || self.wfi_sleeping[core_id]
    }

    fn restarting(&self) -> bool {
        self.periph.sysctrl.clocks.cpu_until > self.current_tick.0
            && (0..2).any(|id| {
                let clocks = &self.periph.sysctrl.clocks;
                clocks.restart(id) != 0 && !self.is_asleep(id)
                    || clocks.waits_apb(id, self.current_tick.0)
            })
    }

    #[inline(always)]
    fn skip_sleep(&mut self, end: Tick, core1_running: bool) {
        let skipped = end.0 - self.current_tick.0;
        self.asleep_skipped_ticks += skipped;
        self.profile.add_total_steps(skipped);
        self.profile.add_timer_settles(skipped);
        self.profile.add_irq_checks(skipped);
        if core1_running {
            self.profile.add_irq_checks(skipped);
        }
        self.current_tick = end;
    }

    /// Optional profile counters that `settle_tick` bumps on every quiet
    /// tick (no-ops unless the `profile` feature is on): one timer settle
    /// pass and one IRQ check per running core.
    #[inline(always)]
    fn count_quiet_tick_probes(&mut self, core1_running: bool) {
        self.profile.inc_timer_settles();
        self.profile.inc_irq_checks();
        if core1_running {
            self.profile.inc_irq_checks();
        }
    }

    /// Exclusive end of the next CPU-only batch starting at `current_tick`,
    /// or `None` when this tick must take the full `step_one` path.
    ///
    /// A tick is quiet when DMA, PIO and GPIO can run locally. That
    /// holds while, for core 0 and (when running) core 1:
    /// - no IRQ line is asserted (`irq_lines`; the settle functions would
    ///   re-pend it, and NMI_MASK routing samples it), no RCP fault NMI is
    ///   latched, the core's SIO RX FIFO is empty (VLD would pend
    ///   SIO_IRQ_FIFO);
    /// - no running core has an unconsumed pending edge, a pending system
    ///   exception or a pending enabled IRQ. Pends arise only in settle_tick
    ///   or through CPU MMIO, which ends the window and settles that tick.
    ///   Once settled, even with SCR.SEVONPEND set, a disabled pending IRQ
    ///   is inert. Shared lines can leave such bits on either core.
    ///   SIO_IRQ_FIFO is level-sensitive: a mismatch between VLD and its
    ///   pending bit needs one settle, even when the IRQ is disabled.
    /// - the tick is before the core's next SysTick fire;
    ///
    /// and globally: HSTX idle with no DMA / TIMER interrupt
    /// asserted, no GPIO re-resolve pending, and the tick is before the
    /// next timer alarm and UART RX deadline. Any linked machine can
    /// change a routed flag, even when its own interrupt masks are clear.
    ///
    /// The window's exclusive end is the earliest of:
    /// - `limit`;
    /// - each timer's alarm `next_due`, rounded down by one microsecond
    ///   (`next_due` reports whole microseconds);
    /// - each UART's next wire event (TX, RX or RX timeout);
    /// - each running core's SysTick `next_fire`;
    /// - the earliest PIO step when any PIO interrupt is enabled or forced.
    ///
    /// There is deliberately no length cap: every other state that could
    /// change what a settle does either is one of those deadlines or ends
    /// the window by a `batch_break` (non-local CPU MMIO, a store that
    /// takes the peer's reservation, faults and errors, exception
    /// entry/return, and DMA escape). WFE / WFI / SEV do not end the
    /// window: window entry excludes pending/asserted IRQs and every
    /// deadline that could raise one, so only the awake core can wake a
    /// sleeper. Its SEV does so in the same lockstep as `step_one`, and
    /// FIFO MMIO or a store that takes the sleeper's reservation breaks the
    /// batch. A core's own reservation loss sets an event that only its own
    /// next WFE sees, so it ends nothing. A core that
    /// falls asleep mid-window takes the O(1) all-asleep skip in
    /// `run_cpu_only_ticks`. Host input arrives only between `run_until`
    /// calls, so a long window cannot miss it.
    ///
    /// Refusal conditions: a GPIO re-resolve is pending, an IRQ line is
    /// asserted, an enabled PWM B-pin DIVMODE slice is present, an RCP fault
    /// NMI is latched, a system exception or an enabled NVIC IRQ is pending,
    /// a core's SIO FIFO level is unsettled, HSTX is active, or a timer/DMA
    /// interrupt is asserted.
    /// Enabled PWM deadlines clamp `due` before pad transitions or wrap IRQs.
    /// UART MIS raised before the first settle is handled by the
    /// `run_until` entry pre-step; a new host-side MIS source must keep
    /// that invariant or refuse the window itself.
    /// After a DMA transfer, readiness is checked on the next tick: with no
    /// channel ready, only a due PIO step can assert DREQ in the window and
    /// DMA rechecks on the following tick.
    #[inline(always)]
    fn cpu_only_window(&mut self, limit: Tick) -> Option<(Tick, bool, bool, bool)> {
        self.quiet_window::<true>(limit)
    }

    #[inline(always)]
    fn quiet_window<const ARM: bool>(&mut self, limit: Tick) -> Option<(Tick, bool, bool, bool)> {
        self.window_with::<ARM, false>(limit)
    }
    fn window_with<const ARM: bool, const GATED: bool>(
        &mut self,
        limit: Tick,
    ) -> Option<(Tick, bool, bool, bool)> {
        let now = self.current_tick.0;
        let retry = self.rcp.until[0].max(self.rcp.until[1]);
        if retry != 0 && retry >= now || self.periph.sysctrl.psm.read(4) & 0xffffff != 0 {
            return None;
        }
        let clocks = &self.periph.sysctrl.clocks;
        if clocks.cpu_until > now
            && (self.restarting()
                || clocks.bus_until > now
                    && (!GATED
                        || self.dma.has_active_channels()
                        || !self.is_asleep(0)
                        || self.core1_running && !self.is_asleep(1)))
        {
            return None;
        }
        if self.bus.xip().size() == 0
            && (!ARM
                || self
                    .periph
                    .qmi
                    .as_ref()
                    .is_some_and(|q| q.active_transfer(self.current_tick.0)))
        {
            return None;
        }
        let off = if GATED {
            self.periph.sysctrl.clocks.off
        } else {
            0
        };
        let spi_wired = self.periph.spi_bus.has_components();
        if spi_wired
            && self
                .periph
                .spi_bus
                .needs_precise_gpio(&self.periph.io_bank0, true)
        {
            return None;
        }
        if self.periph.sysctrl.io_qspi.pins.bank.irq_enabled()
            || self.periph.io_bank0.needs_precise_gpio()
            || (pio_next_due(&self.periph) != u64::MAX
                && !self.periph.io_bank0.pads.ie
                    & (banks(
                        self.periph.sio.gpio.input(),
                        self.periph.sio.gpio_hi.input(),
                    ) | !self.periph.io_bank0.func_mask(31))
                    & ((1 << 48) - 1)
                    != 0)
        {
            return None;
        }
        const FIFO_IRQ: u32 = 1 << SIO_IRQ_FIFO;
        let nvic_busy = |nvic: &Nvic| {
            nvic.any_pending()
                && (nvic.pending_word(0) & (nvic.enabled_word(0) | FIFO_IRQ)
                    | nvic.pending_word(1) & nvic.enabled_word(1))
                    != 0
        };
        let core1 = self.core1_running;
        // Hazard3 samples the lines directly. The inactive NVIC can
        // retain a pending edge after MTIME has been rearmed.
        let busy = if !ARM {
            self.gpio_dirty
                || self.irq_lines[0] != 0
                || (core1 && self.irq_lines[1] != 0)
                || (self.periph.hstx.is_active() && off & gate::HSTX == 0)
        } else if matches!(self.boot_mode, bootrom::BootMode::RomFlash(_)) {
            self.rom_flash_window_busy(core1)
        } else {
            self.gpio_dirty
                || self.irq_lines[0] != 0
                || self.rcp.fault.is_some()
                || self.nvic0.has_pend_edge()
                || self.scs0.has_pend_edge()
                || nvic_busy(&self.nvic0)
                || self.scs0.any_system_exception_pending()
                || self.periph.sio.fifo.has_rx(0)
                || (core1
                    && (self.irq_lines[1] != 0
                        || self.nvic1.has_pend_edge()
                        || self.scs1.has_pend_edge()
                        || nvic_busy(&self.nvic1)
                        || self.scs1.any_system_exception_pending()
                        || self.periph.sio.fifo.has_rx(1)))
                || (self.periph.hstx.is_active() && off & gate::HSTX == 0)
        };
        if busy {
            return None;
        }
        let now = self.current_tick.0;
        if self.periph.sysctrl.usb.irq && off & gate::USB == 0 {
            return None;
        }
        let mut due = if GATED {
            let p = &self.periph;
            let power = if off & gate::REF_POWMAN == 0 {
                p.sysctrl.sys_clock.tick(p.sysctrl.rom.powman.due())
            } else {
                u64::MAX
            };
            let trng = if off & gate::TRNG == 0 {
                p.sysctrl.rom.trng.due()
            } else {
                u64::MAX
            };
            let otp = if off & gate::REF_OTP == 0 {
                p.sysctrl.sys_clock.tick(p.sysctrl.rom.otp.due())
            } else {
                u64::MAX
            };
            limit
                .0
                .min(power)
                .min(trng)
                .min(otp)
                .min(p.sio.interrupts.running_due(off & gate::REF_TICKS != 0))
                .min(p.running_serial_due(off))
        } else {
            limit
                .0
                .min(self.periph.window_due)
                .min(self.periph.i2c_bus.due())
        };
        if self.periph.apb_active {
            // An APB write can leave the pads stale until the first full
            // settle. Lazy windows assume PIO can sample them before any edge.
            if self.periph.apb_pads_dirty
                && (self.periph.io_bank0.func_mask(FUNCSEL_PWM) | self.periph.io_bank0.func_mask(1))
                    != 0
            {
                return None;
            }
            if (off & gate::PWM == 0 && self.periph.pwm.has_enabled_b_pin_divmode())
                || (!GATED && self.periph.apb_irq_asserted())
            {
                return None;
            }
            if self.periph.pwm.has_any_enabled()
                && off & gate::PWM == 0
                && let Some(steps) = self.periph.pwm.next_event_with_dma(
                    self.dma.pwm_mask(),
                    self.periph.io_bank0.func_mask(FUNCSEL_PWM),
                )
            {
                due = due.min(now.saturating_add(steps));
            }
            if let Some(adc_due) = self.periph.adc.next_due()
                && off & gate::ADC == 0
            {
                due = due.min(self.periph.sysctrl.sys_clock.tick(adc_due.0));
            }
        }
        if off & (gate::REF_TICKS | gate::WATCHDOG) == 0 {
            due = due.min(self.periph.sysctrl.watchdog.watchdog_deadline());
        }
        for (timer, mask) in [
            (&mut self.periph.timer0, gate::TIMER0),
            (&mut self.periph.timer1, gate::TIMER1),
        ] {
            if off & (gate::REF_TICKS | mask) != 0 {
                continue;
            }
            if timer.has_irq_enabled() && timer.read(self.current_tick, 0x48) != 0 {
                return None;
            }
            if let Some(t) = timer.next_due(self.current_tick) {
                due = due.min(t.0);
            }
        }
        if self.dma.ints0() | self.dma.ints1() | self.dma.ints2() | self.dma.ints3() != 0 {
            return None;
        }
        // Active DMA runs in the inline-PIO loops (see `quiet_tick_tail`).
        let inline_dma = off & gate::DMA == 0 && self.dma.has_active_channels();
        if inline_dma
            && (!self.dma.can_inline()
                || (self.periph.sysctrl.clocks.dispatch.configured
                    && self.is_asleep(0)
                    && (!core1 || self.is_asleep(1))))
        {
            return None;
        }
        if inline_dma && !self.periph.sysctrl.rom.accessctrl.dma_local_allowed() {
            return None;
        }
        let next_pio = if GATED {
            gate::next_pio(&self.periph, off)
        } else {
            pio_next_due(&self.periph)
        };
        if GATED {
            due = due.min(next_pio);
        }
        let mut inline_pio = inline_dma || (!GATED && next_pio != u64::MAX);
        // Every window, including sleeping and dual-core runs, ends before
        // a routed PIO step. DMA can still escape on a FIFO access.
        if self.periph.pio_irq_enabled() {
            if !GATED && self.periph.pio_irq_lines() != 0 {
                return None;
            }
            due = due.min(next_pio);
            inline_pio = inline_dma;
        }
        if off & gate::UART0 == 0 {
            let wire = self.periph.uart0.next_wire_due();
            due = due.min(self.periph.sysctrl.sys_clock.tick(wire));
        }
        if off & gate::UART1 == 0 {
            let wire = self.periph.uart1.next_wire_due();
            due = due.min(self.periph.sysctrl.sys_clock.tick(wire));
        }
        due = due.min(self.scs0.systick_due(off & gate::REF_TICKS != 0));
        if core1 {
            due = due.min(self.scs1.systick_due(off & gate::REF_TICKS != 0));
        }
        // A tick at `due` must execute the normal settle phase. The
        // CPU-only path may advance only to the tick immediately before it.
        (now.saturating_add(1) < due).then(|| (Tick(due - 1), inline_pio, inline_dma, spi_wired))
    }

    #[inline(never)]
    fn rom_flash_window_busy(&self, core1: bool) -> bool {
        const FIFO_IRQ: u64 = 1 << SIO_IRQ_FIFO;
        let core_busy = |core: usize, nvic: &Nvic, scs: &Scs| {
            let lines = self.irq_lines[core];
            let rx = self.periph.sio.fifo.has_rx(core as u32);
            let pending = nvic.is_pending(SIO_IRQ_FIFO);
            let active = nvic.is_active(SIO_IRQ_FIFO);
            nvic.has_pend_edge()
                || scs.has_pend_edge()
                || nvic.any_pending_enabled()
                || !(active || pending == rx)
                || scs.nmi_mask_bits() & FIFO_IRQ != 0
                || lines & !FIFO_IRQ != 0
                || (lines & FIFO_IRQ != 0) != rx
        };
        self.gpio_dirty
            || self.rcp.fault.is_some()
            || core_busy(0, &self.nvic0, &self.scs0)
            || self.scs0.any_system_exception_pending()
            || (core1
                && (core_busy(1, &self.nvic1, &self.scs1)
                    || self.scs1.any_system_exception_pending()))
            || self.periph.hstx.is_active()
    }

    /// Test-only method form of [`resolve_gpio_with`].
    #[cfg(test)]
    fn resolve_gpio(&mut self) {
        resolve_gpio_with(
            &self.periph,
            &mut self.resolved_gpio,
            &mut self.resolved_gpio_hi,
            &mut self.profile,
        );
    }

    /// Read up to 8 bytes (little-endian) from the memory regions.
    /// Used by the board observation API / assertion DSL.
    pub fn read_memory_u64(&self, addr: u64, width: mimop::assert_dsl::MemWidth) -> Option<u64> {
        let base = u32::try_from(addr).ok()?;
        let n = width.byte_count() as usize;
        let mut buf = [0u8; 8];
        if self.bus.xip().size() == 0 && (0x1000_0000..0x1e00_0000).contains(&base) {
            return (RttMemory::read_memory(self, base, &mut buf[..n]) == n)
                .then(|| u64::from_le_bytes(buf));
        }
        for (i, slot) in buf.iter_mut().enumerate().take(n) {
            *slot = self.read_mem_u8(base.checked_add(i as u32)?)?;
        }
        Some(u64::from_le_bytes(buf))
    }

    fn read_mem_u8(&self, addr: u32) -> Option<u8> {
        if (sysctrl::BOOTRAM..sysctrl::BOOTRAM + 0x1000).contains(&addr)
            || (sysctrl::USB_DPRAM..sysctrl::USB_DPRAM + 0x1000).contains(&addr)
        {
            let s = &self.periph.sysctrl;
            let word = if addr & !0xfff == sysctrl::BOOTRAM {
                s.bootram.read((addr & !3) & 0xfff)
            } else {
                s.usb.word(addr & !3)?
            };
            return Some((word >> ((addr & 3) * 8)) as u8);
        }
        let region = if self.bus.rom().contains(addr) {
            self.bus.rom()
        } else if self.bus.sram().contains(addr) {
            self.bus.sram()
        } else {
            return self.bus.peek_xip8(addr);
        };
        region.read8(addr)
    }

    /// Non-destructive register dump for debugging.
    pub fn debug_summary(&self) -> String {
        match &self.core0 {
            CpuCore::Arm(state) => format!(
                "core0: PC={:#010x} SP={:#010x} | tick={} halted={}",
                state.reg.pc(),
                state.reg.sp_main(),
                self.time().0,
                self.halted
            ),
            CpuCore::RiscV(h) => format!(
                "core0: RISC-V pc={:#010x} sp={:#010x} a0={:#010x} | tick={} halted={}",
                h.pc(),
                h.reg(2),
                h.reg(10),
                self.time().0,
                self.halted
            ),
        }
    }

    /// CPU register snapshot (core 0) for CLI and Web UI.
    pub fn cpu_registers(&self) -> Box<dyn mimop::board::Registers> {
        match &self.core0 {
            CpuCore::Arm(state) => Box::new(state.reg.clone()),
            CpuCore::RiscV(h) => Box::new(crate::snapshot::RiscVSnapshot::from(h.as_ref())),
        }
    }
}

impl Default for Rp2350System {
    fn default() -> Self {
        Self::new()
    }
}

/// RTT control-block memory access for the RP2350.
///
/// Implemented directly (not via the `DebugTarget` blanket impl) because the
/// Phase-G `DebugTarget` surface requires halt/register/breakpoint/reset
/// semantics that RP2350 has not implemented yet — exposing those as
/// silent-stubs through a blanket would be misleading for any future
/// `DebugTarget`-based caller.
///
/// Reads/writes are byte-granular and walk the [`SimpleBus`] memory regions
/// (ROM / XIP / SRAM). Only memory-backed accesses succeed — MMIO is
/// out of scope for the RTT poller, which only ever touches the SRAM
/// control block + ring buffer. Writes use `debug_write8` so software
/// breakpoints in flash would work later if needed, matching the RP2040
/// `DebugTarget::write_memory` semantics.
///
/// **RTT scan range**: RP2350 callers construct an
/// [`mimop::rtt_poller::RttPollerConfig`] with `sram_base = 0x2000_0000`
/// and `sram_size = 520 * 1024` (the full 520 KB SRAM window the SoC
/// exposes). Both the no-symbol SRAM scan and the symbol-driven
/// validation walk that range, so RTT control blocks placed in the
/// upper SRAM half (>= 0x2004_2000) are no longer silently dropped. The
/// RP2350 board crates surface the range via
/// [`mimop::board::Board::rtt_capability`], bundled with a
/// `&mut Rp2350System`; the SoC itself only provides the
/// [`RttMemory`] read/write byte access.
impl RttMemory for Rp2350System {
    // Host reads decode only ROM/XIP/SRAM. Should MMIO peeks be added here,
    // SIO must go through the side-effect-free `Sio::debug_read` (a
    // `Sio::read` of SPINLOCKn would claim the lock).
    fn read_memory(&self, addr: u32, buf: &mut [u8]) -> usize {
        let parked = self
            .periph
            .qmi
            .as_ref()
            .filter(|_| self.bus.xip().size() == 0);
        let mut count = 0;
        for (i, byte) in buf.iter_mut().enumerate() {
            let a = addr.wrapping_add(i as u32);
            let value = if let Some(qmi) = parked
                && (0x1000_0000..0x1e00_0000).contains(&a)
            {
                qmi.host_read8(&self.bus, a)
            } else {
                self.bus
                    .rom()
                    .read8(a)
                    .or_else(|| self.bus.peek_xip8(a))
                    .or_else(|| self.bus.sram().read8(a))
            };
            if let Some(v) = value {
                *byte = v;
                count += 1;
            } else {
                break;
            }
        }
        count
    }

    fn write_memory(&mut self, addr: u32, data: &[u8]) -> usize {
        let mut count = 0;
        for (i, &byte) in data.iter().enumerate() {
            let a = addr.wrapping_add(i as u32);
            // Debug writes bypass read-only (matches RP2040 DebugTarget).
            // RTT writes inherit DebugTarget semantics; the RTT control
            // block lives in SRAM, but allowing ROM/XIP `debug_write8`
            // here mirrors RP2040 use for future SW breakpoint patching.
            if self.bus.rom_mut().debug_write8(a, byte)
                || self.bus.xip_mut().debug_write8(a, byte)
                || self.bus.sram_mut().debug_write8(a, byte)
            {
                count += 1;
            } else {
                break;
            }
        }
        // A host debug write has no owning core here: it clears every
        // reservation on the granules it touched (`crate::exclusive`).
        if count > 0 {
            let lost = self
                .global_monitor
                .observe_write(Master::Debugger, addr, count as u32);
            self.wake_after_losses(lost);
        }
        count
    }
}

// ---------------------------------------------------------------------------
// MMIO decode + CPU bus (mirrors the rp2040 decode_mmio pattern, X-B0)
// ---------------------------------------------------------------------------

/// Address-decode result for the RP2350 MMIO space (subset). Pure
/// address math; access policy lives in the [`SystemBus`] match arms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MmioRegion {
    /// SIO (0xD0000000, 4KB): register offset. No atomic aliases.
    Sio {
        offset: u32,
    },
    /// System Control Space (0xE000E000-0xE000EFFF). Host of the NVIC
    /// (0x100-0x4FC) and the SCB / SysTick / debug registers (0xD00+).
    /// MVP routes recognised offsets to [`Nvic`]/[`Scs`]; unknown
    /// offsets in this window read as 0 and absorb writes.
    Scs {
        offset: u32,
    },
    /// RP2350 EPPB (0xE008_0000, 4 KB, core-local): NMI_MASK0/1 are
    /// modelled in the per-core [`Scs`]; the rest reads 0.
    Eppb {
        offset: u32,
    },
    /// PPB outside the SCS window (debug / FPB / etc.) — silent-stubbed.
    Ppb,
    /// UART0/UART1 (PL011). Offset 0x000 is the side-effect DR.
    Uart {
        index: usize,
        offset: u32,
        write_kind: WriteKind,
    },
    /// PL022 SPI0/SPI1.
    Spi {
        index: usize,
        offset: u32,
        write_kind: WriteKind,
    },
    /// DW_apb_i2c I2C0/I2C1.
    I2c {
        index: usize,
        offset: u32,
        write_kind: WriteKind,
    },
    Adc {
        offset: u32,
        write_kind: WriteKind,
    },
    Pwm {
        offset: u32,
        write_kind: WriteKind,
    },
    /// TIMER0/TIMER1.
    Timer {
        index: usize,
        offset: u32,
        write_kind: WriteKind,
    },
    /// DMA controller. Base block 0x5000_0000..0x5000_0FFF (4KB) plus the
    /// three peripheral atomic aliases (XOR/SET/CLR) up to 0x5000_3FFF.
    /// `offset` is normalised into the 0x000..0xFFF base block and
    /// `write_kind` carries the alias semantics, applied by `write_reg`.
    ///
    /// 16-channel layout — channel stride 0x40, channel block
    /// 0x000..0x400; global registers from 0x400 (INTR/INTE/INTF/INTS,
    /// N_CHANNELS @ 0x468 on RP2350).
    Dma {
        offset: u32,
        write_kind: WriteKind,
    },
    /// PIO block (PIO0/1/2). Each block is a 4 KB register window with
    /// three peripheral atomic aliases (XOR/SET/CLR) at +0x1000 /
    /// +0x2000 / +0x3000, totalling a 16 KB region per block. `index`
    /// selects 0/1/2, `offset` is normalised into 0x000..0xFFF, and
    /// `write_kind` carries the atomic-alias semantics; `write_reg`
    /// applies the RMW.
    Pio {
        index: usize,
        offset: u32,
        write_kind: WriteKind,
    },
    /// HSTX_CTRL (APB, 0x400C_0000): `offset` alias-stripped.
    HstxCtrl {
        offset: u32,
        write_kind: WriteKind,
    },
    /// HSTX_FIFO (AHB FASTPERI, 0x5060_0000): STAT @0, FIFO @4. Decoded
    /// with the same XOR/SET/CLR alias window as the DMA/PIO blocks.
    HstxFifo {
        offset: u32,
        write_kind: WriteKind,
    },
    XipAux {
        offset: u32,
    },
    /// Anything else: alias-stripped address for the IO_BANK0 scan.
    Other {
        addr: u32,
        write_kind: WriteKind,
    },
}

/// RP2350 PIO base addresses (datasheet §11.2): PIO0/1/2 occupy three
/// consecutive 16 KB windows starting at 0x5020_0000. Each window
/// covers the 4 KB register block plus three atomic aliases.
const PIO0_BASE: u32 = 0x5020_0000;
const PIO1_BASE: u32 = 0x5030_0000;
const PIO2_BASE: u32 = 0x5040_0000;
const PIO_WINDOW: u32 = 0x4000; // 4 KB block + 3 × 4 KB aliases

const SPI0_BASE: u32 = 0x4008_0000;
const SPI1_BASE: u32 = 0x4008_8000;
const I2C0_BASE: u32 = 0x4009_0000;
const I2C1_BASE: u32 = 0x4009_8000;
const ADC_BASE: u32 = 0x400a_0000;
const PWM_BASE: u32 = 0x400a_8000;
const SPI_DR_OFFSET: u32 = 0x08;

fn i2c_offset_has_read_side_effect(offset: u32) -> bool {
    offset == IC_DATA_CMD
        || offset == mimop_rp_common::dw_apb_i2c::IC_CLR_RESTART_DET
        || (0x40..=0x68).contains(&offset)
}

/// RP2350 EPPB base (datasheet §3.7.5, `EPPB_BASE` in the SDK).
const EPPB_BASE: u32 = 0xE008_0000;

/// Decode an MMIO address into region + offset + atomic-alias semantics.
fn decode_mmio(address: u32) -> MmioRegion {
    if (SIO_BASE..SIO_END).contains(&(address & !0x20000)) {
        return MmioRegion::Sio {
            offset: address - SIO_BASE,
        };
    }
    // System Control Space (0xE000E000-0xE000EFFF): SCS — NVIC, SysTick,
    // SCB. Only stubs a few registers (notably CPACR @ 0xE000ED88
    // for FPU-enable writes); everything else inside this 4KB window
    // also lands here and is silent-stubbed (read=0, write accepted).
    if (0xE000_E000..0xE000_F000).contains(&address) {
        return MmioRegion::Scs {
            offset: address - 0xE000_E000,
        };
    }
    if (EPPB_BASE..EPPB_BASE + 0x1000).contains(&address) {
        return MmioRegion::Eppb {
            offset: address - EPPB_BASE,
        };
    }
    if address >= 0xE000_0000 {
        return MmioRegion::Ppb;
    }
    let address = io_address(address);
    // APB atomic-alias decode (XOR/SET/CLR at +0x1000/+0x2000/+0x3000).
    let (write_kind, addr) = if (0x4000_0000..0x5000_0000).contains(&address) {
        WriteKind::from_apb_address(address)
    } else {
        (WriteKind::Normal, address)
    };
    if (UART0_BASE..UART0_BASE + UART_SIZE).contains(&addr) {
        return MmioRegion::Uart {
            index: 0,
            offset: addr - UART0_BASE,
            write_kind,
        };
    }
    if (UART1_BASE..UART1_BASE + UART_SIZE).contains(&addr) {
        return MmioRegion::Uart {
            index: 1,
            offset: addr - UART1_BASE,
            write_kind,
        };
    }
    for (index, base) in [(0, SPI0_BASE), (1, SPI1_BASE)] {
        if (base..base + 0x1000).contains(&addr) {
            return MmioRegion::Spi {
                index,
                offset: addr - base,
                write_kind,
            };
        }
    }
    for (index, base) in [(0, I2C0_BASE), (1, I2C1_BASE)] {
        if (base..base + 0x1000).contains(&addr) {
            return MmioRegion::I2c {
                index,
                offset: addr - base,
                write_kind,
            };
        }
    }
    if (ADC_BASE..ADC_BASE + 0x1000).contains(&addr) {
        return MmioRegion::Adc {
            offset: addr - ADC_BASE,
            write_kind,
        };
    }
    if (PWM_BASE..PWM_BASE + 0x1000).contains(&addr) {
        return MmioRegion::Pwm {
            offset: addr - PWM_BASE,
            write_kind,
        };
    }
    if (TIMER0_BASE..TIMER0_BASE + TIMER_SIZE).contains(&addr) {
        return MmioRegion::Timer {
            index: 0,
            offset: addr - TIMER0_BASE,
            write_kind,
        };
    }
    if (HSTX_CTRL_BASE..HSTX_CTRL_BASE + 0x1000).contains(&addr) {
        return MmioRegion::HstxCtrl {
            offset: addr - HSTX_CTRL_BASE,
            write_kind,
        };
    }
    if (TIMER1_BASE..TIMER1_BASE + TIMER_SIZE).contains(&addr) {
        return MmioRegion::Timer {
            index: 1,
            offset: addr - TIMER1_BASE,
            write_kind,
        };
    }
    if (0x5000_0000..0x5000_4000).contains(&address) {
        let (dma_kind, dma_base) = WriteKind::from_apb_address(address);
        return MmioRegion::Dma {
            offset: dma_base - 0x5000_0000,
            write_kind: dma_kind,
        };
    }
    // PIO0/1/2. Same peripheral atomic-alias scheme as the DMA — the
    // 4 KB register block has XOR/SET/CLR mirrors at +0x1000/+0x2000/
    // +0x3000, and PIO::write_reg applies the atomic via WriteKind
    // (existing RP2040 behavior, preserved by the rp-common hoist).
    // Order matters: PIO0 (0x5020_0000) sits inside the broader APB
    // address space but is decoded as its own peripheral, not the
    // upstream `Other` bucket.
    for (idx, base) in [(0usize, PIO0_BASE), (1, PIO1_BASE), (2, PIO2_BASE)] {
        if (base..base + PIO_WINDOW).contains(&address) {
            let (pio_kind, pio_block_addr) = WriteKind::from_apb_address(address);
            return MmioRegion::Pio {
                index: idx,
                offset: pio_block_addr - base,
                write_kind: pio_kind,
            };
        }
    }
    if (0x5050_0000..0x5050_1000).contains(&address) {
        return MmioRegion::XipAux {
            offset: address - 0x5050_0000,
        };
    }
    if (HSTX_FIFO_BASE..HSTX_FIFO_BASE + 0x4000).contains(&address) {
        let (kind, block_addr) = WriteKind::from_apb_address(address);
        return MmioRegion::HstxFifo {
            offset: block_addr - HSTX_FIFO_BASE,
            write_kind: kind,
        };
    }
    if (sysctrl::USB_REGS..sysctrl::USB_REGS + 0x4000).contains(&address) {
        let (kind, block_addr) = WriteKind::from_apb_address(address);
        return MmioRegion::Other {
            addr: block_addr,
            write_kind: kind,
        };
    }
    // §13.1 uses all offset bits for OTP rows, without APB atomic aliases.
    if address >> 16 == 0x4013 {
        return MmioRegion::Other {
            addr: address,
            write_kind: WriteKind::Normal,
        };
    }
    MmioRegion::Other { addr, write_kind }
}

/// ` BFAR=...` when CFSR.BFARVALID is set (halt-reason decoration).
fn bfar_suffix(scs: &Scs) -> String {
    if scs.cfsr() & crate::scs::cfsr::BFARVALID != 0 {
        format!(" BFAR={:#010x}", scs.bfar())
    } else {
        String::new()
    }
}

/// True when the MPU is enabled and `state`'s execution priority is
/// negative (NMI, HardFault, FAULTMASK): the MPU then only applies with
/// `MPU_CTRL.HFNMIENA`. Not computed while the MPU is disabled.
fn mpu_negative_priority(mpu: &Mpu, state: &crate::cpu::CpuState, scs: &Scs) -> bool {
    mpu.enabled() && crate::sysexc::execution_priority_is_negative(state, scs)
}

/// Which accesses of the core more than its MPU can refuse.
#[inline(always)]
fn restriction(privileged: bool, scs: &Scs, periph: &Peripherals) -> Restriction {
    let access = &periph.sysctrl.rom.accessctrl;
    if scs.restricts_accesses() || !access.memories_open() {
        Restriction::All
    } else if privileged && access.open() {
        Restriction::None
    } else {
        Restriction::Peripherals
    }
}

// ---------------------------------------------------------------------------
impl<Ctx, B: WindowFetch<Ctx>, P> WindowFetch<Ctx> for LenientBus<'_, B, P> {
    fn fetch_window(&self, ctx: &Ctx, pc: u32) -> FetchWindow {
        self.inner.fetch_window(ctx, pc)
    }
    fn fetch_memory(&self, memory: Memory) -> &mimop_rp_common::memory::FlatMemory {
        self.inner.fetch_memory(memory)
    }
    #[cfg(test)]
    fn window_read16(&self, window: &FetchWindow, addr: u32) -> u16 {
        self.inner.window_read16(window, addr)
    }
}

/// CPU view of the RP2350 bus fabric: memory regions via `SimpleBus`,
/// peripherals via [`decode_mmio`] routing.
type SystemBus<'a, L = CoreBusBinding<'a>> = CpuBus<'a, L, true>;
// A window admits ordinary memory until the first MMIO exit. A store
// sequence can still arm a monitor for its remaining peripheral writes.
type QuietBus<'a, L = CoreBusBinding<'a>> = CpuBus<'a, L, false>;

struct CpuBus<'a, L, const WATCH: bool> {
    bus: &'a mut SimpleBus,
    /// SIO / IO_BANK0 / UART / TIMER / PIO / HSTX, behind one `&mut`.
    periph: &'a mut Peripherals,
    /// DMA controller (16 channels, RP2350): register-level R/W.
    dma: &'a mut DmaControllerN<16>,
    /// Global exclusive monitor: every SRAM write by this core is reported
    /// to it, and LDREX/STREX go through `read_exclusive` /
    /// `write_exclusive`.
    monitor: &'a mut GlobalMonitor,
    tick: Tick,
    local: L,
    /// Side effects of this instruction's bus accesses, behind one `&mut`.
    effects: &'a mut BusEffects,
}

/// The Non-secure alias of the System Control Space.
const SCS_NS_ALIAS: std::ops::Range<u32> = 0xE002_E000..0xE002_F000;
const SCS_ICSR: u32 = 0xD04;
const SCS_MPU: std::ops::Range<u32> = 0xD90..0xDC9;
const SCS_ITNS0: u32 = 0x380;
const SCS_ITNS1: u32 = 0x384;
const SCS_STIR: u32 = 0xF00;
const SCS_CCR: u32 = 0xD14;
const CCR_USERSETMPEND: u32 = 1 << 1;

impl CoreBusBinding<'_> {
    /// Read the Non-secure view of the System Control Space: what Non-secure
    /// code finds at its own address and Secure code at the alias.
    #[cold]
    fn read_scs_ns(&mut self, offset: u32, now: u64) -> u32 {
        match offset & !3 {
            offset @ crate::systick::SYST_CSR..=crate::systick::SYST_CALIB => {
                self.scs.ns_systick_read(offset, now)
            }
            SCS_ICSR => {
                self.scs.ns_read(SCS_ICSR)
                    | crate::sysexc::icsr_status(self.scs, self.nvic, self.irq_mask)
            }
            offset if SCS_MPU.contains(&offset) => self.scs.ns_mpu.read(offset - SCS_MPU.start),
            offset => self
                .nvic
                .ns_read_reg(offset)
                .unwrap_or_else(|| self.scs.ns_read(offset)),
        }
    }

    #[cold]
    fn write_scs_ns(&mut self, offset: u32, value: u32, now: u64) {
        match offset & !3 {
            offset @ crate::systick::SYST_CSR..=crate::systick::SYST_CALIB => {
                self.scs.ns_systick_write(offset, value, now);
            }
            offset if SCS_MPU.contains(&offset) => {
                self.scs.ns_mpu.write(offset - SCS_MPU.start, value);
            }
            SCS_STIR => {
                let irq = (value & 0x1ff) as u8;
                if value & 0x100 == 0 && self.nvic.targets_non_secure(irq) {
                    self.nvic.set_pending(irq);
                }
            }
            offset => {
                if !self.nvic.ns_write_reg(offset, value) {
                    self.scs.ns_write(offset, value);
                }
            }
        }
    }

    /// Whether unprivileged code of the current state can use an address of
    /// the Private Peripheral Bus.
    fn unprivileged_ppb(&self, address: u32) -> bool {
        let non_secure = self.scs.non_secure();
        let pends = |ccr: u32| ccr & CCR_USERSETMPEND != 0;
        match address & !3 {
            // The ITM ignores the writes it does not allow.
            0xE000_0000..=0xE000_0FFF => true,
            0xE000_EF00 if non_secure => pends(self.scs.ns_read(SCS_CCR)),
            0xE000_EF00 => pends(self.scs.read(SCS_CCR)),
            0xE002_EF00 if !non_secure => pends(self.scs.ns_read(SCS_CCR)),
            _ => false,
        }
    }
}

/// Whether the access of a processor reaches the bus fabric with the
/// Non-secure attribute (§10.6).
fn fabric_non_secure(
    periph: &Peripherals,
    effects: &BusEffects,
    local: &CoreBusBinding<'_>,
    address: u32,
) -> bool {
    effects.nonsecure
        || local.arm_privileged.is_some()
            && (periph
                .sysctrl
                .rom
                .accessctrl
                .forces_non_secure(local.core_id)
                || local.scs.addresses_non_secure(address))
}

/// The core-local portion of a shared bus view.
struct CoreBusBinding<'a> {
    // Hazard3 checks its own effective data privilege in HartBus.
    arm_privileged: Option<bool>,
    nvic: &'a mut Nvic,
    scs: &'a mut Scs,
    /// BASEPRI / FAULTMASK captured at the start of the instruction.
    irq_mask: crate::nvic::IrqMask,
    core_id: u32,
}

/// Bus context naming the executing core at the type level. The dual quiet
/// loop keeps one bus for both cores and reaches each core's binding at a
/// constant offset, instead of rebinding the bus twice per tick (DESIGN.md
/// §10.13).
pub(crate) struct CoreCtx<const CORE: usize>;

/// Where a system bus finds the core-local binding named by `Ctx`.
trait CoreBusStorage<'a, Ctx> {
    fn core(&self, ctx: &Ctx) -> &CoreBusBinding<'a>;
    fn core_mut(&mut self, ctx: &Ctx) -> &mut CoreBusBinding<'a>;
}

impl<'a> CoreBusStorage<'a, ()> for CoreBusBinding<'a> {
    fn core(&self, _: &()) -> &CoreBusBinding<'a> {
        self
    }
    fn core_mut(&mut self, _: &()) -> &mut CoreBusBinding<'a> {
        self
    }
}

impl<'a, const CORE: usize> CoreBusStorage<'a, CoreCtx<CORE>> for [CoreBusBinding<'a>; 2] {
    fn core(&self, _: &CoreCtx<CORE>) -> &CoreBusBinding<'a> {
        &self[CORE]
    }
    fn core_mut(&mut self, _: &CoreCtx<CORE>) -> &mut CoreBusBinding<'a> {
        &mut self[CORE]
    }
}

/// Side effects of one instruction's bus accesses, propagated from the
/// `SystemBus` view back to `step_core`. Grouped behind a single `&mut`
/// for the same per-instruction construction-cost reason as
/// [`Peripherals`].
#[derive(Debug, Default, PartialEq, Eq)]
struct BusEffects {
    dma_master: Option<u8>,
    /// The access carries the Non-secure attribute. The bus sets it for DMA and RISC-V; see
    /// [`CpuBus::otp_access`] for the Arm cores.
    nonsecure: bool,
    /// The access comes from the debug port of a core.
    debugger: bool,
    /// GPIO output / FUNCSEL may have changed (seeded from, and written
    /// back to, `Rp2350System::gpio_dirty`).
    gpio_dirty: bool,
    /// Applied after the instruction, before the next core runs on this tick.
    deferred: Option<Deferred>,
    /// True when this step drained a value from `core_id`'s own RX FIFO
    /// via FIFO_RD. The *other* core (the FIFO sender) sees its `RDY` rise
    /// and must be woken from any WFE waiting on a `multicore_fifo_push_blocking`-
    /// style spin. Consumed by step_core.
    fifo_drained: bool,
    /// Any peripheral or control register access that is not window-local
    /// (`Peripherals::window_local_read`, PIO locality) ends a CPU-only run.
    /// Reservation losses also end the window to preserve core order.
    /// Sticky across an instruction's accesses.
    mmio_accessed: bool,
    /// A pollable PIO status register was read; arms the fast-forward on the
    /// next quiet window.
    poll_hint: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Deferred {
    FifoPush {
        target: u32,
    },
    NsPush {
        target: u32,
    },
    ReservationLost {
        core: u32,
    },
    RomAction,
    /// The core changed its security state or a register of the other state.
    SecurityState {
        reservation_lost: Option<LostBy>,
    },
}

/// The core that lost a reservation. An enum keeps [`Deferred`] small.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LostBy {
    Core0,
    Core1,
}
const _: () =
    assert!(std::mem::size_of::<Option<Deferred>>() == std::mem::size_of::<Option<u32>>());

impl<'a, L, const WATCH: bool> CpuBus<'a, L, WATCH> {
    #[inline(always)]
    fn observe_core_write(&mut self, writer: u32, addr: u32, len: u32) {
        if self.monitor.is_reserved() {
            self.observe_core_write_slow(writer, addr, len);
        }
    }

    #[inline(never)]
    fn observe_core_write_slow(&mut self, writer: u32, addr: u32, len: u32) {
        if self.monitor.observe_write(Master::Core(writer), addr, len) != 0 {
            // Only the peer can lose a reservation. Its next slot may be
            // on this tick, so the quiet window must end here.
            self.effects.mmio_accessed = true;
            self.effects.deferred = Some(Deferred::ReservationLost { core: 1 - writer });
        }
    }

    #[inline(always)]
    fn direct_pio_index(address: u32) -> Option<usize> {
        let relative = address.wrapping_sub(PIO0_BASE);
        let index = (relative >> 20) as usize;
        if index < 3 && (relative & 0x000F_C000) == 0 {
            Some(index)
        } else {
            None
        }
    }

    /// Side-effect-free twin of the MMIO routing: `true` when
    /// `route_read32` / `route_write32` would accept the word at `word_addr`. Every
    /// decoded region answers except an `Other` address outside IO_BANK0
    /// and the system-control blocks; probe and access must agree.
    fn mmio_routable(&self, word_addr: u32) -> bool {
        match decode_mmio(word_addr) {
            MmioRegion::Other { addr, .. } => {
                if self.periph.qmi.is_some()
                    && ((crate::qmi::BASE..crate::qmi::BASE + 0x1000).contains(&addr)
                        || (0x400c_8000..0x400c_9000).contains(&addr))
                {
                    return true;
                }
                self.periph.io_bank0.contains(addr)
                    || sysctrl::contains(addr)
                    || sysctrl::RomMmio::contains(addr)
            }
            MmioRegion::XipAux { offset } => {
                self.periph.qmi.is_some() && matches!(offset, 0 | 4 | 8)
            }
            _ => true,
        }
    }

    fn route_read32<Ctx>(&mut self, ctx: &Ctx, address: u32) -> Option<u32>
    where
        L: CoreBusStorage<'a, Ctx>,
    {
        // UART flag polling stays local until the next clock change.
        if (address == UART0_BASE + 0x18 || address == UART1_BASE + 0x18)
            && !self.periph.sysctrl.uart_clock_refresh_due(self.tick.0)
            && self.periph.sysctrl.clocks.off == 0
        {
            return Some(if address == UART0_BASE + 0x18 {
                self.periph.uart0.read(0x18)
            } else {
                self.periph.uart1.read(0x18)
            });
        }
        let local = self.local.core_mut(ctx);
        if address >> 28 == 5
            && let Some(index) = Self::direct_pio_index(address)
        {
            if self.periph.sysctrl.clocks.off & (gate::PIO0 << index) != 0 {
                return None;
            }
            let offset = address & 0xFFF;
            let pio = match index {
                0 => &mut self.periph.pio0,
                1 => &mut self.periph.pio1,
                _ => &mut self.periph.pio2,
            };
            self.effects.mmio_accessed |= !pio.cpu_access_stays_local(offset & !3, false);
            self.effects.poll_hint |= PioBlock::is_poll_register(offset & !3);
            return Some(pio.cpu_read(offset));
        }
        let region = decode_mmio(address);
        self.effects.mmio_accessed |= !self.periph.window_local_read(&region, self.tick);
        match region {
            MmioRegion::Sio { offset } => {
                // §3.1.1: the attribute of the access selects the bank, and
                // Secure code reaches the other one at the alias.
                let alias = offset >= 0x20000;
                let from_ns = fabric_non_secure(self.periph, self.effects, local, address);
                let ns = alias || from_ns;
                let offset = offset & 0xfff;
                if alias && from_ns || !self.periph.sio.permits(local.core_id, offset, ns) {
                    return None;
                }
                self.effects.poll_hint |= offset == GPIO_IN;
                if matches!(offset, 4 | 8) {
                    let live = self.periph.sio_debug_read(local.core_id, offset);
                    let cfg = &self.periph.sysctrl.syscfg;
                    let shift = if offset == 8 { 32 } else { 0 };
                    let v = (cfg.inputs.sample(
                        self.tick.0,
                        (live as u64) << shift,
                        (cfg.read(offset) as u64) << shift,
                    ) >> shift) as u32;
                    return Some(if ns {
                        v & self.periph.sysctrl.rom.accessctrl.read(offset + 8)
                    } else {
                        v
                    });
                }
                if ns && !(0x80..=0xff).contains(&offset) {
                    if (4..=0x4c).contains(&offset) {
                        let mask = self.periph.sysctrl.rom.accessctrl.read(
                            if matches!(offset, 8 | 0x14 | 0x34) {
                                16
                            } else {
                                12
                            },
                        );
                        return Some(self.periph.sio_debug_read(local.core_id, offset) & mask);
                    }
                    self.effects.fifo_drained |=
                        offset == 0x58 && self.periph.sio.ns_fifo.has_rx(local.core_id);
                    let v = self.periph.sio.ns_read(local.core_id, offset);
                    self.periph.refresh_irq_poll();
                    return Some(v);
                }
                // FIFO_RD pops from the local RX FIFO. If we drained a real
                // value (not the empty-read ROE path), the *sender* core's
                // RDY (TX-not-full) rises and must wake from any blocking
                // push spin. Detect by sampling has_rx before the pop.
                if offset == 0x058 {
                    if self.periph.sio.fifo.has_rx(local.core_id) {
                        self.effects.fifo_drained = true;
                    } else {
                        let value = self.periph.sio.read(local.core_id, offset);
                        self.periph.refresh_irq_poll();
                        return Some(value);
                    }
                } else if offset >= 0x1a0 {
                    self.periph.sio.interrupts.advance(self.tick.0);
                }
                let value = self.periph.sio.read(local.core_id, offset);
                Some(value)
            }
            // SysTick: reads advance the counter to the current tick and
            // SYST_CSR clears COUNTFLAG.
            MmioRegion::Scs { offset } if local.scs.non_secure() => {
                Some(local.read_scs_ns(offset, self.tick.0))
            }
            MmioRegion::Scs {
                offset: offset @ crate::systick::SYST_CSR..=crate::systick::SYST_CALIB,
            } => Some(local.scs.systick_read(offset & !3, self.tick.0)),
            // ICSR: VECTPENDING / ISRPENDING need this core's NVIC.
            MmioRegion::Scs {
                offset: 0xD04..=0xD07,
            } => Some(
                local.scs.read(0xD04)
                    | crate::sysexc::icsr_status(local.scs, local.nvic, local.irq_mask),
            ),
            MmioRegion::Scs {
                offset: offset @ (SCS_ITNS0 | SCS_ITNS1),
            } => Some(local.nvic.itns(usize::from(offset == SCS_ITNS1))),
            MmioRegion::Scs { offset } => Some(
                // NVIC registers take precedence; anything they don't
                // recognise falls through to the SCB / debug stub set
                // hosted by `Scs`.
                local
                    .nvic
                    .read_reg(offset)
                    .unwrap_or_else(|| local.scs.read(offset)),
            ),
            MmioRegion::Eppb { offset } => Some(local.scs.eppb_read(offset & !3)),
            MmioRegion::Ppb if address == 0xe0001000 => Some(local.scs.dwt_control()),
            MmioRegion::Ppb if address == 0xe0001004 => Some(local.scs.cycles(self.tick.0)),
            MmioRegion::Ppb if address < 0xe0001000 => Some(local.scs.itm.read(address & 4095)),
            MmioRegion::Ppb if SCS_NS_ALIAS.contains(&address) && address != 0xe002_e004 => {
                Some(if local.scs.non_secure() {
                    0
                } else {
                    local.read_scs_ns(address & 0xfff, self.tick.0)
                })
            }
            MmioRegion::Ppb if address == 0xe002_e004 => {
                Some(local.scs.read(crate::scs::OFFSET_ICTR))
            }
            MmioRegion::Ppb => Some(0),
            _ if self.periph.sysctrl.clocks.blocked(address) => None,
            MmioRegion::Adc { .. } | MmioRegion::HstxCtrl { .. }
                if stalls_apb(
                    self.periph,
                    self.effects,
                    local.core_id,
                    address,
                    self.tick.0,
                ) =>
            {
                None
            }
            region @ (MmioRegion::Spi { .. }
            | MmioRegion::I2c { .. }
            | MmioRegion::Adc { .. }
            | MmioRegion::Pwm { .. }) => self.periph.apb_read(region, self.tick),
            MmioRegion::Uart { index, offset, .. } => {
                self.periph.refresh_uart_clock_if_due(self.tick.0);
                let uart = if index == 0 {
                    &mut self.periph.uart0
                } else {
                    &mut self.periph.uart1
                };
                if offset == 0x000 {
                    let word = uart.read_dr();
                    if self.periph.io_bank0.modem_active() {
                        self.effects.gpio_dirty = true;
                        self.periph.sample_modem(self.tick.0);
                    }
                    Some(word)
                } else {
                    Some(uart.read(offset))
                }
            }
            MmioRegion::Timer { index, offset, .. } => {
                Some(self.periph.read_timer(index, offset, self.tick))
            }
            MmioRegion::Dma { offset, .. } => {
                let level = self.periph.sysctrl.rom.accessctrl.dma_cpu_level(
                    local.core_id,
                    local.arm_privileged.unwrap_or(true),
                    fabric_non_secure(self.periph, self.effects, local, address),
                )?;
                self.dma
                    .register_allowed(offset, level, false)
                    .then(|| self.dma.register_read(offset, level))
            }
            MmioRegion::Pio { index, offset, .. } => {
                // CPU-side reads use `read_reg_mut` so RXFx pops drain
                // the corresponding RX FIFO (matches RP2040 SystemBus).
                let pio = match index {
                    0 => &mut self.periph.pio0,
                    1 => &mut self.periph.pio1,
                    _ => &mut self.periph.pio2,
                };
                Some(pio.read_reg_mut(offset))
            }
            MmioRegion::HstxCtrl { offset, .. } => Some(self.periph.hstx.read_ctrl(offset)),
            MmioRegion::HstxFifo { offset, .. } => Some(self.periph.hstx.read_fifo(offset)),
            MmioRegion::XipAux { .. } if self.xip_permission(ctx, address).is_err() => None,
            MmioRegion::XipAux { offset: 0 } => self
                .periph
                .qmi
                .as_mut()
                .map(|q| q.read_xip_ctrl_mapped(self.bus, 0x1c)),
            MmioRegion::XipAux { offset: 4 } => self.periph.qmi.as_mut().map(|qmi| qmi.read(4)),
            MmioRegion::XipAux { offset: 8 } => self.periph.qmi.as_mut().map(|qmi| qmi.read(8)),
            MmioRegion::XipAux { .. } => None,
            MmioRegion::Other { addr, .. } => {
                if matches!(addr & 0xffff8000, 0x400c8000 | 0x400d0000)
                    && self.xip_permission(ctx, address).is_err()
                {
                    return None;
                }
                if let Some(qmi) = &mut self.periph.qmi {
                    if (crate::qmi::BASE..crate::qmi::BASE + 0x1000).contains(&addr) {
                        qmi.advance_direct(self.bus, self.tick.0);
                        return Some(qmi.read(addr - crate::qmi::BASE));
                    }
                    if (0x400c_8000..0x400c_9000).contains(&addr) {
                        return Some(qmi.read_xip_ctrl_mapped(self.bus, addr - 0x400c_8000));
                    }
                }
                if self.periph.io_bank0.contains(addr) {
                    let mask = self.gpio_restriction(ctx, addr).unwrap_or(u32::MAX);
                    return Some(self.periph.read_io(addr) & mask);
                }
                self.check_peripheral_access(ctx, addr, false).ok()?;
                if stalls_apb(
                    self.periph,
                    self.effects,
                    self.local.core(ctx).core_id,
                    addr,
                    self.tick.0,
                ) {
                    return None;
                }
                if let Some(mask) = self.gpio_restriction(ctx, addr) {
                    return sysctrl::read_mut(self.periph, addr, self.tick.0).map(|v| v & mask);
                }
                if addr & !0xffff == 0x4013_0000 {
                    return self.read_otp(ctx, addr, 3).ok();
                }
                if addr & !0xfff == 0x4012_0000 {
                    if !sysctrl::RomMmio::contains(addr) {
                        return None;
                    }
                    let access = self.otp_access(ctx);
                    let value = self.periph.sysctrl.rom.otp.read(addr & 0xfff, access);
                    self.periph.refresh_irq_poll();
                    return value;
                }
                sysctrl::read_mut(self.periph, addr, self.tick.0)
            }
        }
    }

    fn route_write32<Ctx>(&mut self, ctx: &Ctx, address: u32, value: u32) -> bool
    where
        L: CoreBusStorage<'a, Ctx>,
    {
        let local = self.local.core_mut(ctx);
        let region = decode_mmio(address);
        let mmio_before = self.effects.mmio_accessed;
        self.effects.mmio_accessed = true;
        match region {
            MmioRegion::Sio { offset } => {
                let alias = offset >= 0x20000;
                let from_ns = fabric_non_secure(self.periph, self.effects, local, address);
                let ns = alias || from_ns;
                let offset = offset & 0xfff;
                if alias && from_ns || !self.periph.sio.permits(local.core_id, offset, ns) {
                    return false;
                }
                let value = if ns && (0x10..=0x4c).contains(&offset) {
                    let mask = self.periph.sysctrl.rom.accessctrl.read(12 + (offset & 4));
                    let keep = if matches!(offset, 0x10 | 0x14 | 0x30 | 0x34) {
                        self.periph.sio.debug_read(local.core_id, offset) & !mask
                    } else {
                        0
                    };
                    value & mask | keep
                } else if ns && !(0x80..=0xff).contains(&offset) {
                    if self.periph.sio.ns_write(local.core_id, offset, value) {
                        self.effects.deferred = Some(Deferred::NsPush {
                            target: local.core_id ^ 1,
                        });
                    }
                    self.periph.refresh_irq_poll();
                    return true;
                } else {
                    value
                };
                let effect = self
                    .periph
                    .sio
                    .write_at(local.core_id, offset, value, self.tick.0);
                if (0x14..=0x4c).contains(&offset) && offset & 7 == 4 {
                    self.periph.settle_qspi();
                }
                match effect {
                    SioWriteEffect::GpioDirty => {
                        self.effects.gpio_dirty = true;
                        self.periph.record_pio_inputs(self.tick.0);
                    }
                    SioWriteEffect::FifoEvent { target_core } => {
                        self.effects.deferred = Some(Deferred::FifoPush {
                            target: target_core,
                        });
                    }
                    SioWriteEffect::None => {
                        if offset >= 0x180 || matches!(offset, 0x50 | 0x54) {
                            self.periph.refresh_irq_poll();
                        }
                    }
                }
                true
            }
            MmioRegion::Scs { offset } if local.scs.non_secure() => {
                local.write_scs_ns(offset, value, self.tick.0);
                true
            }
            MmioRegion::Scs {
                offset: offset @ crate::systick::SYST_CSR..=crate::systick::SYST_CALIB,
            } => {
                local.scs.systick_write(offset & !3, value, self.tick.0);
                true
            }
            MmioRegion::Scs {
                offset: offset @ (SCS_ITNS0 | SCS_ITNS1),
            } => {
                local.nvic.set_itns(usize::from(offset == SCS_ITNS1), value);
                true
            }
            MmioRegion::Scs { offset: SCS_STIR } => {
                if value & 0x100 == 0 {
                    local.nvic.set_pending(value as u8);
                }
                true
            }
            MmioRegion::Scs { offset } => {
                if local.nvic.write_reg(offset, value) {
                    return true;
                }
                if offset == 0xdfc && value & !(1 << 24) != 0 {
                    self.periph.sysctrl.leniency.record(Leniency::FirmwareTrace);
                }
                if offset == 0xdfc {
                    local.scs.write_trace(address, value, self.tick.0);
                    return true;
                }
                let handled = local.scs.write(offset, value);
                // AIRCR (§3.7.5) requests a warm reset of this core only.
                if offset == 0xd0c && local.scs.sysresetreq {
                    self.periph.sysctrl.rom.schedule_sysresetreq();
                    self.effects.deferred.get_or_insert(Deferred::RomAction);
                }
                handled
            }
            MmioRegion::Eppb { offset } => {
                local.scs.eppb_write(offset & !3, value);
                true
            }
            MmioRegion::Ppb => {
                if SCS_NS_ALIAS.contains(&address) {
                    if !local.scs.non_secure() {
                        local.write_scs_ns(address & 0xfff, value, self.tick.0);
                    }
                } else if matches!(address, 0xe0001000 | 0xe0001004) {
                    if address == 0xe0001000 && value & 0xff_ffff & !0x800001 != 0 {
                        self.periph.sysctrl.leniency.record(Leniency::FirmwareTrace);
                    }
                    local.scs.write_trace(address, value, self.tick.0);
                } else if address < 0xe0001000 {
                    let privileged = local.arm_privileged.unwrap_or(true);
                    if !local.scs.itm.write(address & 4095, value, 4, privileged) {
                        self.periph.sysctrl.leniency.record(Leniency::FirmwareTrace);
                    }
                } else if matches!(address,0xe0001000..=0xe0002fff|0xe0040000..=0xe0042fff) {
                    self.periph.sysctrl.leniency.record(Leniency::FirmwareTrace);
                }
                true
            }
            _ if self.periph.sysctrl.clocks.blocked(address) => false,
            MmioRegion::Adc { .. } | MmioRegion::HstxCtrl { .. }
                if stalls_apb(
                    self.periph,
                    self.effects,
                    local.core_id,
                    address,
                    self.tick.0,
                ) =>
            {
                false
            }
            region @ (MmioRegion::Spi { .. }
            | MmioRegion::I2c { .. }
            | MmioRegion::Adc { .. }
            | MmioRegion::Pwm { .. }) => {
                if matches!(region, MmioRegion::Pwm { .. }) {
                    self.effects.gpio_dirty = true;
                }
                self.periph.apb_write(region, value, self.tick)
            }
            MmioRegion::Uart {
                index,
                offset,
                write_kind,
            } => {
                self.periph.refresh_uart_clock_if_due(self.tick.0);
                let uart = if index == 0 {
                    &mut self.periph.uart0
                } else {
                    &mut self.periph.uart1
                };
                let effective = if write_kind == WriteKind::Normal || offset == 0 {
                    value
                } else {
                    write_kind.apply(uart.read(offset), value)
                };
                uart.write(offset, effective);
                if offset != 0 && self.periph.io_bank0.modem_active() {
                    self.effects.gpio_dirty = true;
                    self.periph.sample_modem(self.tick.0);
                }
                true
            }
            MmioRegion::Timer {
                index,
                offset,
                write_kind,
            } => {
                let timer = if index == 0 {
                    &mut self.periph.timer0
                } else {
                    &mut self.periph.timer1
                };
                timer.write_kind(self.tick, offset, value, write_kind);
                true
            }
            MmioRegion::Dma { offset, write_kind } => {
                let Some(level) = self.periph.sysctrl.rom.accessctrl.dma_cpu_level(
                    local.core_id,
                    local.arm_privileged.unwrap_or(true),
                    fabric_non_secure(self.periph, self.effects, local, address),
                ) else {
                    return false;
                };
                if !self.dma.register_allowed(offset, level, true) {
                    return false;
                }
                self.dma
                    .register_write(offset, level, value, write_kind, self.tick);
                true
            }
            MmioRegion::Pio {
                index,
                offset,
                write_kind,
            } => {
                let pio = match index {
                    0 => &mut self.periph.pio0,
                    1 => &mut self.periph.pio1,
                    _ => &mut self.periph.pio2,
                };
                self.effects.mmio_accessed =
                    mmio_before | !pio.cpu_access_stays_local(offset & !3, true);
                if (PIO_TXF0..=PIO_TXF3).contains(&offset) {
                    pio.write_reg(offset, value, write_kind, self.tick);
                } else {
                    if pio_v1::invalid_config(pio, offset, write_kind, value) {
                        return false;
                    }
                    // Firmware that skips RESETS still reaches the PIO here.
                    self.periph.start_pio_inputs(self.tick.0);
                    if mimop_rp_common::pio::link::is_sm_instr(offset) {
                        self.periph.sample_forced_pins(index, self.tick);
                    }
                    mimop_rp_common::pio::link::write_linked(
                        self.periph.pio_blocks_mut(),
                        index,
                        offset,
                        value,
                        write_kind,
                        self.tick,
                    );
                    self.periph.refresh_pio_config();
                }
                // PIO writes can change gpio_out / gpio_oe immediately
                // (forced exec via SMx_INSTR, PINCTRL changes, CTRL.SM_DISABLE
                // dropping outputs). Be conservative and mark dirty until
                // PioBlock returns a fine-grained effect; a false positive
                // costs at most one extra resolve_gpio on the next step.
                self.effects.gpio_dirty = true;
                true
            }
            MmioRegion::HstxCtrl { offset, write_kind } => {
                self.periph.hstx.write_ctrl(offset, value, write_kind);
                // EN low / BITx changes can move the idle clock outputs.
                self.effects.gpio_dirty = true;
                true
            }
            MmioRegion::HstxFifo { offset, write_kind } => {
                self.periph.hstx.write_fifo(offset, value, write_kind);
                true
            }
            MmioRegion::XipAux { .. } if self.xip_permission(ctx, address).is_err() => false,
            MmioRegion::XipAux { offset: 4 } => {
                if let Some(qmi) = &mut self.periph.qmi {
                    qmi.sync_flash(self.tick.0);
                    qmi.advance_direct(self.bus, self.tick.0);
                    qmi.write_mapped(
                        self.bus,
                        4,
                        value,
                        mimop::components::spi_nor::LineLevels::default(),
                    );
                    true
                } else {
                    false
                }
            }
            MmioRegion::XipAux { .. } => false,
            MmioRegion::Other { addr, write_kind } => {
                if matches!(addr & 0xffff8000, 0x400c8000 | 0x400d0000)
                    && self.xip_permission(ctx, address).is_err()
                {
                    return false;
                }
                if let Some(qmi) = &mut self.periph.qmi {
                    if (crate::qmi::BASE..crate::qmi::BASE + 0x1000).contains(&addr) {
                        qmi.advance_direct(self.bus, self.tick.0);
                        let offset = addr - crate::qmi::BASE;
                        let value = if write_kind == WriteKind::Normal || offset == 8 {
                            value
                        } else {
                            write_kind.apply(qmi.read(offset), value)
                        };
                        let lines =
                            mimop::components::spi_nor::LineLevels(std::array::from_fn(|lane| {
                                let pad = self.periph.sysctrl.pads.read_qspi(12 + lane as u32 * 4);
                                match pad & 0x0c {
                                    0x08 => mimop::components::spi_nor::LineLevel::PullUp,
                                    0x04 => mimop::components::spi_nor::LineLevel::PullDown,
                                    _ => mimop::components::spi_nor::LineLevel::Floating,
                                }
                            }));
                        qmi.sync_flash(self.tick.0);
                        qmi.write_mapped(self.bus, offset, value, lines);
                        return true;
                    }
                    if (0x400c_8000..0x400c_9000).contains(&addr) {
                        let offset = addr - 0x400c_8000;
                        let value = if write_kind == WriteKind::Normal {
                            value
                        } else {
                            write_kind.apply(qmi.read_xip_ctrl_mapped(self.bus, offset), value)
                        };
                        qmi.write_xip_ctrl_mapped(self.bus, offset, value);
                        return true;
                    }
                }
                let (value, write_kind) = match self.gpio_restriction(ctx, addr) {
                    None | Some(u32::MAX) => (value, write_kind),
                    Some(0) => return true,
                    Some(mask) => self
                        .periph
                        .restrict_gpio_write(addr, mask, value, write_kind),
                };
                let pins = &self.periph.sysctrl.io_qspi.pins;
                let off = addr & 0xfff;
                let needs_flash = match addr & !0xfff {
                    0x4003_0000 => pins.needs_flash(off, value, write_kind),
                    0x4004_0000 => pins.pad_needs_flash(
                        off,
                        write_kind.apply(self.periph.sysctrl.pads.read_qspi(addr & 0xfff), value),
                    ),
                    _ => false,
                };
                if needs_flash {
                    // Route through the standard lenient warning/retry path.
                    return false;
                }
                if self.periph.io_bank0.contains(addr) {
                    self.periph.write_io(addr, value, write_kind, self.tick.0);
                    self.periph.refresh_irq_poll();
                    if self.periph.i2c_bus.wired() {
                        self.periph.sync_i2c(self.tick.0);
                    }
                    self.effects.gpio_dirty = true;
                    return true;
                }
                // §2.2.1 and §10.2.2. ROM accepts stores and retains its contents.
                if addr < bootrom::ROM_SIZE as u32 {
                    return true;
                }
                if self.check_peripheral_access(ctx, addr, true).is_err()
                    || stalls_apb(
                        self.periph,
                        self.effects,
                        self.local.core(ctx).core_id,
                        addr,
                        self.tick.0,
                    )
                {
                    return false;
                }
                if addr & !0xffff == 0x4013_0000 {
                    // §13.3.1. Programming goes through the SBPI bridge.
                    return false;
                }
                if addr & !0xfff == 0x4012_0000 {
                    if !sysctrl::RomMmio::contains(addr) {
                        return false;
                    }
                    let access = self.otp_access(ctx);
                    let otp = &mut self.periph.sysctrl.rom.otp;
                    let accepted = otp.write(addr & 0xfff, value, write_kind, access);
                    self.periph.refresh_irq_poll();
                    return accepted;
                }
                let handled = if addr & !0xfff == sysctrl::ACCESSCTRL {
                    let non_secure = self.non_secure_access(ctx, address);
                    let writer = if self.effects.debugger {
                        sysctrl::Writer::debugger(non_secure)
                    } else {
                        sysctrl::Writer::core(self.local.core(ctx).core_id, non_secure)
                    };
                    sysctrl::write_accessctrl(
                        self.periph,
                        writer,
                        addr,
                        value,
                        write_kind,
                        self.tick.0,
                    )
                } else {
                    sysctrl::write(self.periph, addr, value, write_kind, self.tick.0)
                };
                if addr & !0xfff == 0x40060000
                    && let Some(q) = &mut self.periph.qmi
                {
                    q.restrict_xip(self.bus, self.periph.sysctrl.rom.accessctrl.restrict_xip());
                }
                if matches!(addr, 0x5011004c | 0x50110078)
                    || addr & !0xfff == 0x40060000
                    || (0x4003_8004..=0x4003_80c0).contains(&addr)
                {
                    self.effects.gpio_dirty = true;
                    if self.periph.i2c_bus.wired() {
                        self.periph.sync_i2c(self.tick.0);
                    }
                }
                if self.periph.sysctrl.rom.has_pending_action() {
                    self.effects.deferred.get_or_insert(Deferred::RomAction);
                }
                if addr & !0x3000 == 0x4001_8004
                    && let Some(held) = self.periph.sysctrl.psm.proc1_transition()
                {
                    self.periph.sysctrl.rom.schedule_proc1_transition(held);
                    self.effects.deferred.get_or_insert(Deferred::RomAction);
                }
                handled
            }
        }
    }

    fn write_narrow<Ctx>(
        &mut self,
        ctx: &Ctx,
        address: u32,
        value: u32,
        width: u32,
    ) -> Result<(), BusError>
    where
        L: CoreBusStorage<'a, Ctx>,
    {
        let word = address & !3;
        let shift = (address & 3) * 8;
        let mask = (u32::MAX >> (32 - width * 8)) << shift;
        let merge = |old: u32| (old & !mask) | (value << shift);
        let data = match word {
            // §12.13.3. WDATA consumes exactly the transferred bytes.
            _ if word & !0x7000 == 0x400f_8004 => {
                self.periph
                    .sysctrl
                    .rom
                    .sha
                    .push(self.tick.0, &value.to_le_bytes()[..width as usize]);
                self.effects.mmio_accessed = true;
                return Ok(());
            }
            0x5010_0000..=0x5010_0fff => merge(self.periph.sysctrl.usb.word(word).unwrap()),
            0x400e_0000..=0x400e_03ff => merge(self.periph.sysctrl.bootram.read(word & 0xfff)),
            0xe0000000..=0xe000007c if address == word => {
                let local = self.local.core_mut(ctx);
                let privileged = local.arm_privileged.unwrap_or(true);
                if !local.scs.itm.write(word & 127, value, width, privileged) {
                    self.periph.sysctrl.leniency.record(Leniency::FirmwareTrace);
                }
                self.effects.mmio_accessed = true;
                return Ok(());
            }
            // PPB set/clear and W1C writes must leave unrelated bits inactive.
            0xe000_e100..=0xe000_e2ff | 0xe000_ed28..=0xe000_ed2f => value << shift,
            0xe002_e100..=0xe002_e2ff | 0xe002_ed28..=0xe002_ed2f => value << shift,
            0xe002_e000..=0xe002_efff => {
                let now = self.tick.0;
                merge(self.local.core_mut(ctx).read_scs_ns(word & 0xfff, now))
            }
            0xe000_e000..=0xe000_efff if self.local.core(ctx).scs.non_secure() => {
                let now = self.tick.0;
                merge(self.local.core_mut(ctx).read_scs_ns(word & 0xfff, now))
            }
            0xe000_e000..=0xe000_efff => {
                let local = self.local.core_mut(ctx);
                let off = word & 0xfff;
                merge(
                    local
                        .nvic
                        .read_reg(off)
                        .unwrap_or_else(|| local.scs.read(off)),
                )
            }
            0xe008_0000..=0xe008_0fff => {
                merge(self.local.core_mut(ctx).scs.eppb_read(word & 0xfff))
            }
            0xe000_0000.. => return Err(BusError::Refused { address }),
            _ => io_data(address, value, width),
        };
        self.route_write32(ctx, word, data)
            .then_some(())
            .ok_or_else(|| self.rejected_access(address))
    }
}

impl<Ctx, L, const WATCH: bool> WindowFetch<Ctx> for CpuBus<'_, L, WATCH> {
    #[inline(always)]
    fn fetch_memory(&self, memory: Memory) -> &mimop_rp_common::memory::FlatMemory {
        self.bus.memory(memory as usize)
    }

    #[cold]
    #[inline(never)]
    fn fetch_window(&self, _ctx: &Ctx, pc: u32) -> FetchWindow {
        let memory = match pc >> 28 {
            0 => Memory::Rom,
            1 => Memory::Xip,
            2 => Memory::Sram,
            _ => return FetchWindow::EMPTY,
        };
        let mem = self.bus.memory(memory as usize);
        let w = FetchWindow {
            lo: mem.base(),
            len: mem.size() as u32,
            memory,
        };
        if !w.contains(pc) {
            if mem.size() == 0
                && matches!(memory, Memory::Xip)
                && let Some(r) = self
                    .periph
                    .qmi
                    .as_ref()
                    .and_then(|q| q.fetch_range(self.bus, pc))
            {
                return FetchWindow {
                    lo: r.start,
                    len: r.end - r.start,
                    memory: Memory::Parked,
                };
            }
            return FetchWindow::EMPTY;
        }
        #[cfg(debug_assertions)]
        for addr in [w.lo, w.lo + w.len - 1] {
            debug_assert!(!crate::cpu::execute::is_execute_never(addr));
        }
        w
    }

    #[cfg(test)]
    fn window_read16(&self, w: &FetchWindow, addr: u32) -> u16 {
        let mem = <Self as WindowFetch<Ctx>>::fetch_memory(self, w.memory);
        let off = (addr - mem.base()) as usize;
        u16::from_le_bytes(mem.as_slice()[off..off + 2].try_into().unwrap())
    }
}

impl<'a, L, const WATCH: bool> CpuBus<'a, L, WATCH> {
    fn probe_xip(
        q: &crate::qmi::Qmi,
        address: u32,
        width: AccessWidth,
        kind: BusAccessKind,
        ns: bool,
    ) -> Result<(), BusError> {
        let len = mimop::bus::width_bytes(width);
        if !address.is_multiple_of(len) {
            return Err(BusError::Alignment { address, width });
        }
        q.probe_xip(address, len, kind == BusAccessKind::Write, ns)
            .then_some(())
            .ok_or(if ns {
                BusError::Refused { address }
            } else {
                BusError::Unmapped { address }
            })
    }

    /// The bits of a GPIO control register that this access can use, if it is Non-secure.
    fn gpio_restriction<Ctx>(&self, ctx: &Ctx, address: u32) -> Option<u32>
    where
        L: CoreBusStorage<'a, Ctx>,
    {
        ((0x4002_8000..0x4004_4000).contains(&address) && self.non_secure_access(ctx, address))
            .then(|| self.periph.gpio_register_mask(address))
    }

    fn non_secure_access<Ctx>(&self, ctx: &Ctx, address: u32) -> bool
    where
        L: CoreBusStorage<'a, Ctx>,
    {
        fabric_non_secure(self.periph, self.effects, self.local.core(ctx), address)
    }

    /// Whether the access is a Non-secure one.
    fn xip_permission<Ctx>(&self, ctx: &Ctx, address: u32) -> Result<bool, BusError>
    where
        L: CoreBusStorage<'a, Ctx>,
    {
        let local = self.local.core(ctx);
        let Some(privileged) = local.arm_privileged else {
            return Ok(false);
        };
        let access = &self.periph.sysctrl.rom.accessctrl;
        let ns = self.non_secure_access(ctx, address);
        if let Some(off @ (0x18 | 0xe0 | 0xe4 | 0xe8)) = riscv::permission_register(address)
            && !access.core_allowed(off, local.core_id, privileged, ns)
        {
            return Err(BusError::Refused { address });
        }
        Ok(ns)
    }

    #[cold]
    #[inline(never)]
    fn nonsecure_xip<const N: usize>(
        &mut self,
        address: u32,
        core: u32,
        write: Option<u32>,
    ) -> Result<u32, BusError> {
        let error = BusError::Refused { address };
        let q = self.periph.qmi.as_mut().ok_or(error.clone())?;
        q.begin_access(self.tick.0, core as usize);
        let value = q
            .transfer_xip::<N>(self.bus, address, write, true)
            .ok_or(error)?;
        self.effects.mmio_accessed |= q.stalled(core as usize, self.tick.0);
        Ok(value)
    }

    fn read_xip_alias<const N: usize>(&mut self, address: u32, core: u32) -> Option<[u8; N]> {
        if address >> 28 != 1 {
            return None;
        }
        let qmi = self.periph.qmi.as_mut()?;
        if !qmi.exact() && (0x1000_0000..0x1100_0000).contains(&address) && !qmi.xip_blocked() {
            self.periph
                .sysctrl
                .leniency
                .record(Leniency::XipCacheUnmodelled);
        }
        qmi.begin_access(self.tick.0, core as usize);
        let result = qmi.read_alias(self.bus, address);
        self.effects.mmio_accessed |= qmi.stalled(core as usize, self.tick.0);
        result
    }

    fn check_peripheral_access<Ctx>(
        &self,
        ctx: &Ctx,
        address: u32,
        write: bool,
    ) -> Result<(), BusError>
    where
        L: CoreBusStorage<'a, Ctx>,
    {
        if self.periph.sysctrl.clocks.blocked(address) {
            return Err(BusError::Refused { address });
        }
        if address & !0x3fff == 0x40100000 {
            let local = self.local.core(ctx);
            let rom = &self.periph.sysctrl.rom;
            if let Some(privileged) = local.arm_privileged {
                let ns = self.non_secure_access(ctx, address);
                if !rom
                    .accessctrl
                    .core_allowed(0xb0, local.core_id, privileged, ns)
                    || ns && !rom.powman.ns_allowed(address, write)
                {
                    return Err(BusError::Refused { address });
                }
            }
        }
        if sysctrl::usb_address(address) {
            let local = self.local.core(ctx);
            // §10.6.3: USBCTRL gates both the register bank and DPRAM.
            if let Some(privileged) = local.arm_privileged
                && !self.periph.sysctrl.rom.accessctrl.core_allowed(
                    0x48,
                    local.core_id,
                    privileged,
                    self.non_secure_access(ctx, address),
                )
            {
                return Err(BusError::Refused { address });
            }
        }
        Ok(())
    }

    // Lenient MMIO may retry an unmapped access. A rejected USB access
    // has already reached a real slave and must fault in either policy.
    #[cold]
    fn rejected_access(&self, address: u32) -> BusError {
        let address = io_address(address);
        if self.periph.sysctrl.clocks.blocked(address)
            || self.periph.sysctrl.clocks.infra_off & gate::infra(address) != 0
            || self.periph.sysctrl.crossing_stopped(address, self.tick.0)
            || address & !0x3fff == 0x4010_0000 && address & 0xfff <= 0xec
            || address >> 16 == 0x4013
            || address & !0x3fff == 0x4012_0000 && self.effects.nonsecure
            || sysctrl::usb_address(address)
            || matches!(
                decode_mmio(address),
                MmioRegion::Dma { .. } | MmioRegion::Sio { .. }
            )
        {
            BusError::Refused { address }
        } else {
            BusError::Unmapped { address }
        }
    }

    fn otp_access<Ctx>(&mut self, ctx: &Ctx) -> sysctrl::OtpAccess
    where
        L: CoreBusStorage<'a, Ctx>,
    {
        const OTP: u32 = 0x4012_0000;
        self.effects.nonsecure |= self.non_secure_access(ctx, OTP);
        let s = &self.periph.sysctrl;
        sysctrl::OtpAccess {
            now: s.sys_clock.time(self.tick.0),
            nonsecure: self.effects.nonsecure,
            e28: self.periph.e28,
            ref_hz: s.clk_ref_hz(self.tick.0),
        }
    }

    /// Read the word of an OTP data aperture. `lanes` names the 16-bit halves that the access
    /// consumes. A guarded ECC read only checks those.
    fn read_otp<Ctx>(&mut self, ctx: &Ctx, address: u32, lanes: u32) -> Result<u32, BusError>
    where
        L: CoreBusStorage<'a, Ctx>,
    {
        let access = self.otp_access(ctx);
        let lanes = if self.periph.e17 { 3 } else { lanes };
        let otp = &mut self.periph.sysctrl.rom.otp;
        let value = otp.read_data(address & !3, lanes, access);
        self.periph.refresh_irq_poll();
        value.map_err(|()| BusError::Refused { address })
    }

    /// A narrow read of the OTP data, which needs to know which half it asks for.
    fn read_otp_lane<Ctx>(&mut self, ctx: &Ctx, address: u32) -> Result<u32, BusError>
    where
        L: CoreBusStorage<'a, Ctx>,
    {
        self.check_peripheral_access(ctx, address, false)?;
        let core = self.local.core(ctx).core_id;
        if self.periph.sysctrl.clocks.blocked(address)
            || stalls_apb(self.periph, self.effects, core, address, self.tick.0)
        {
            return Err(BusError::Refused { address });
        }
        self.effects.mmio_accessed = true;
        self.read_otp(ctx, address, 1 << (address >> 1 & 1))
            .map(|word| word >> ((address & 3) * 8))
    }

    #[inline(never)]
    fn read8_slow<Ctx>(&mut self, ctx: &Ctx, address: u32) -> Result<u8, BusError>
    where
        L: CoreBusStorage<'a, Ctx>,
    {
        if address >> 28 == 1 && self.xip_permission(ctx, address)? {
            return self
                .nonsecure_xip::<1>(address, self.local.core(ctx).core_id, None)
                .map(|v| v as u8);
        }
        if let Some([value]) = self.read_xip_alias::<1>(address, self.local.core(ctx).core_id) {
            return Ok(value);
        }
        if address < 0x3000_0000
            && let Ok(value) = self.bus.read8(ctx, address)
        {
            return Ok(value);
        }
        if address >> 16 == 0x4013 {
            return self.read_otp_lane(ctx, address).map(|v| v as u8);
        }
        if let Some(word) = self.route_read32(ctx, address & !3) {
            let byte_idx = address & 3;
            return Ok((word >> (byte_idx * 8)) as u8);
        }
        Err(self.rejected_access(address))
    }

    #[inline(never)]
    fn write8_slow<Ctx>(&mut self, ctx: &Ctx, address: u32, value: u8) -> Result<(), BusError>
    where
        L: CoreBusStorage<'a, Ctx>,
    {
        if !WATCH && self.periph.sysctrl.clocks.bus_until > self.tick.0 {
            self.check_bus(ctx, address)?;
        }
        if address >> 28 == 1 && self.xip_permission(ctx, address)? {
            return self
                .nonsecure_xip::<1>(
                    address,
                    self.local.core(ctx).core_id,
                    Some(u32::from(value)),
                )
                .map(|_| ());
        }
        if self.periph.sysctrl.clocks.blocked(address) {
            return Err(BusError::Refused { address });
        }
        if address >> 28 == 1
            && let Some(qmi) = self.periph.qmi.as_mut()
        {
            let core = self.local.core(ctx).core_id as usize;
            qmi.begin_access(self.tick.0, core);
            if qmi.write_alias(self.bus, address, [value]) {
                self.effects.mmio_accessed |= qmi.stalled(core, self.tick.0);
                return Ok(());
            }
            if (0x1800_0000..0x1c00_0000).contains(&address) {
                qmi.maintain(self.bus, address);
                return Ok(());
            }
        }
        if self.bus.write8(ctx, address, value).is_ok() {
            self.observe_core_write(self.local.core(ctx).core_id, address, 1);
            return Ok(());
        }
        self.write_narrow(ctx, address, value.into(), 1)
    }

    #[inline(never)]
    fn read16_slow<Ctx>(&mut self, ctx: &Ctx, address: u32) -> Result<u16, BusError>
    where
        L: CoreBusStorage<'a, Ctx>,
    {
        if address >> 28 == 1 && self.xip_permission(ctx, address)? {
            return self
                .nonsecure_xip::<2>(address, self.local.core(ctx).core_id, None)
                .map(|v| v as u16);
        }
        if !address.is_multiple_of(2) {
            return Err(BusError::Alignment {
                address,
                width: AccessWidth::HalfWord,
            });
        }
        if let Some(bytes) = self.read_xip_alias::<2>(address, self.local.core(ctx).core_id) {
            return Ok(u16::from_le_bytes(bytes));
        }
        if address < 0x3000_0000
            && let Ok(value) = self.bus.read16(ctx, address)
        {
            return Ok(value);
        }
        if address >> 16 == 0x4013 {
            return self.read_otp_lane(ctx, address).map(|v| v as u16);
        }
        if let Some(word) = self.route_read32(ctx, address & !3) {
            let hw_idx = (address >> 1) & 1;
            return Ok((word >> (hw_idx * 16)) as u16);
        }
        Err(self.rejected_access(address))
    }

    #[inline(never)]
    fn write16_slow<Ctx>(&mut self, ctx: &Ctx, address: u32, value: u16) -> Result<(), BusError>
    where
        L: CoreBusStorage<'a, Ctx>,
    {
        if !WATCH && self.periph.sysctrl.clocks.bus_until > self.tick.0 {
            self.check_bus(ctx, address)?;
        }
        if address >> 28 == 1 && self.xip_permission(ctx, address)? {
            return self
                .nonsecure_xip::<2>(
                    address,
                    self.local.core(ctx).core_id,
                    Some(u32::from(value)),
                )
                .map(|_| ());
        }
        if self.periph.sysctrl.clocks.blocked(address) {
            return Err(BusError::Refused { address });
        }
        if address >> 28 == 1
            && let Some(qmi) = self.periph.qmi.as_mut()
        {
            let core = self.local.core(ctx).core_id as usize;
            qmi.begin_access(self.tick.0, core);
            if qmi.write_alias(self.bus, address, value.to_le_bytes()) {
                self.effects.mmio_accessed |= qmi.stalled(core, self.tick.0);
                return Ok(());
            }
            if (0x1800_0000..0x1c00_0000).contains(&address) {
                qmi.maintain(self.bus, address);
                return Ok(());
            }
        }
        match self.bus.write16(ctx, address, value) {
            Ok(()) => {
                self.observe_core_write(self.local.core(ctx).core_id, address, 2);
                return Ok(());
            }
            Err(e @ BusError::Alignment { .. }) => return Err(e),
            Err(_) => {}
        }
        self.write_narrow(ctx, address, value.into(), 2)
    }

    #[inline(never)]
    fn read32_slow<Ctx>(&mut self, ctx: &Ctx, address: u32) -> Result<u32, BusError>
    where
        L: CoreBusStorage<'a, Ctx>,
    {
        // Keep peripheral addresses out of the memory decoder.
        if !address.is_multiple_of(4) {
            return Err(BusError::Alignment {
                address,
                width: AccessWidth::Word,
            });
        }
        if address < 0x3000_0000 {
            if address >> 28 == 1 {
                let core = self.local.core(ctx).core_id;
                if self.xip_permission(ctx, address)? {
                    return self.nonsecure_xip::<4>(address, core, None);
                }
                if let Some(bytes) = self.read_xip_alias::<4>(address, core) {
                    return Ok(u32::from_le_bytes(bytes));
                }
            }
            return self.bus.read32(ctx, address);
        }
        self.route_read32(ctx, address)
            .ok_or_else(|| self.rejected_access(address))
    }

    #[inline(never)]
    fn write32_slow<Ctx>(&mut self, ctx: &Ctx, address: u32, value: u32) -> Result<(), BusError>
    where
        L: CoreBusStorage<'a, Ctx>,
    {
        if !WATCH && self.periph.sysctrl.clocks.bus_until > self.tick.0 {
            self.check_bus(ctx, address)?;
        }
        if address >> 28 == 1 && self.xip_permission(ctx, address)? {
            return self
                .nonsecure_xip::<4>(address, self.local.core(ctx).core_id, Some(value))
                .map(|_| ());
        }
        if address >> 28 == 1
            && let Some(qmi) = self.periph.qmi.as_mut()
        {
            let core = self.local.core(ctx).core_id as usize;
            qmi.begin_access(self.tick.0, core);
            if qmi.write_alias(self.bus, address, value.to_le_bytes()) {
                self.effects.mmio_accessed |= qmi.stalled(core, self.tick.0);
                return Ok(());
            }
            if (0x1800_0000..0x1c00_0000).contains(&address) {
                qmi.maintain(self.bus, address);
                return Ok(());
            }
        }
        if !address.is_multiple_of(4) {
            return Err(BusError::Alignment {
                address,
                width: AccessWidth::Word,
            });
        }
        if address < 0x3000_0000 && self.bus.write32(ctx, address, value).is_ok() {
            self.observe_core_write(self.local.core(ctx).core_id, address, 4);
            return Ok(());
        }
        if self.route_write32(ctx, address, value) {
            return Ok(());
        }
        Err(self.rejected_access(address))
    }

    #[inline(never)]
    fn probe_words_slow<Ctx>(
        &self,
        ctx: &Ctx,
        addr: u32,
        count: u32,
        kind: BusAccessKind,
    ) -> Result<(), BusError>
    where
        L: CoreBusStorage<'a, Ctx>,
    {
        for i in 0..count {
            self.probe(
                ctx,
                addr.wrapping_add(i.wrapping_mul(4)),
                AccessWidth::Word,
                kind,
            )?;
        }
        Ok(())
    }
}

impl<'a, L, const WATCH: bool> CpuBus<'a, L, WATCH> {
    #[cold]
    fn check_bus<Ctx>(&mut self, ctx: &Ctx, address: u32) -> Result<(), BusError>
    where
        L: CoreBusStorage<'a, Ctx>,
    {
        let clocks = &mut self.periph.sysctrl.clocks;
        if clocks.apb.busy > self.tick.0 && address >> 28 == 4 && self.effects.dma_master.is_none()
        {
            // The access retires in issue order. The core waits for the bridge.
            clocks.wait_apb(self.local.core(ctx).core_id as usize);
            self.effects.mmio_accessed = true;
        }
        if clocks.infra_off != 0 && clocks.infra_off & gate::infra(address) != 0
            || self.periph.sysctrl.syscfg.memory.until > self.tick.0
                && self
                    .periph
                    .sysctrl
                    .syscfg
                    .memory
                    .blocked::<true>(address, self.tick.0)
        {
            return Err(BusError::Refused { address });
        }
        if self.periph.sysctrl.busctrl.active() {
            self.periph.sysctrl.busctrl.access(
                self.tick.0,
                self.effects
                    .dma_master
                    .unwrap_or(self.local.core(ctx).core_id as u8),
                address,
            );
        }
        Ok(())
    }
}

impl<'a, Ctx, L: CoreBusStorage<'a, Ctx>, const WATCH: bool> BusAccessor<Ctx>
    for CpuBus<'a, L, WATCH>
{
    fn tt_attribution(
        &self,
        ctx: &Ctx,
        address: u32,
        alt: bool,
        unpriv: bool,
        _privileged: bool,
    ) -> Option<u32> {
        let scs = &self.local.core(ctx).scs;
        let security = scs.security.as_ref()?;
        if security.context.non_secure {
            return None;
        }
        let response = crate::security::tt_security(security.sau.attribute(address));
        Some(if alt {
            let privileged = !unpriv && security.context.other_privileged;
            response & !0xff80_0000 | scs.ns_mpu.tt(address, privileged)
        } else {
            response
        })
    }

    #[cold]
    fn is_non_secure_instruction(&self, ctx: &Ctx, address: u32) -> bool {
        self.local
            .core(ctx)
            .scs
            .security
            .as_ref()
            .is_some_and(|s| !s.sau.refuses_fetch(address, true))
    }

    fn is_non_secure(&self, ctx: &Ctx) -> bool {
        self.local.core(ctx).scs.non_secure()
    }

    #[cold]
    fn security_changed(&mut self, _ctx: &Ctx) {
        self.effects.mmio_accessed = true;
        let reservation_lost = match self.effects.deferred {
            Some(Deferred::ReservationLost { core: 0 }) => Some(LostBy::Core0),
            Some(Deferred::ReservationLost { .. }) => Some(LostBy::Core1),
            Some(Deferred::SecurityState { reservation_lost }) => reservation_lost,
            _ => None,
        };
        self.effects.deferred = Some(Deferred::SecurityState { reservation_lost });
    }

    fn check_security(
        &self,
        ctx: &Ctx,
        address: u32,
        bytes: u32,
        fetch: bool,
    ) -> Result<bool, BusError> {
        use crate::security::Attribute;
        let Some(security) = &self.local.core(ctx).scs.security else {
            return Ok(true);
        };
        let (sau, non_secure) = (&security.sau, security.context.non_secure);
        let violation = BusError::SecurityViolation { address };
        if !fetch {
            let secure =
                |address| sau.attribute_for(address, false, true).attribute != Attribute::NonSecure;
            return if non_secure
                && (secure(address) || bytes > 1 && secure(address.wrapping_add(bytes - 1)))
            {
                Err(violation)
            } else {
                Ok(true)
            };
        }
        if !sau.refuses_fetch(address, non_secure) {
            return Ok(true);
        }
        let callable = sau.attribute_for(address, true, non_secure).attribute == Attribute::Nsc;
        if !non_secure || !callable {
            return Err(violation);
        }
        // SG is the one instruction that Non-secure code can fetch here:
        // two equal halfwords, either of which can be the one fetched.
        let is_sg = |address| self.bus.read16_memory(address) == Some(0xE97F);
        if !is_sg(address) || !is_sg(address.wrapping_add(2)) && !is_sg(address.wrapping_sub(2)) {
            return Err(violation);
        }
        let scs = &self.local.core(ctx).scs;
        if scs
            .ns_mpu
            .allows_fetch(address, security.context.other_privileged)
        {
            Ok(false)
        } else {
            Err(BusError::AccessViolation { address })
        }
    }

    fn check_fabric(
        &self,
        ctx: &Ctx,
        address: u32,
        privileged: bool,
        write: bool,
    ) -> Result<(), BusError> {
        let local = self.local.core(ctx);
        if (0xE000_0000..0xE010_0000).contains(&address) {
            return if privileged || local.unprivileged_ppb(address) {
                Ok(())
            } else {
                Err(BusError::PrivilegeViolation { address })
            };
        }
        let access = &self.periph.sysctrl.rom.accessctrl;
        let ns = self.non_secure_access(ctx, address);
        if riscv::permission_register(address)
            .is_some_and(|off| !access.core_allowed(off, local.core_id, privileged, ns))
            || write && !privileged && address & 0xffff_8000 == 0x4006_0000
            || ns && riscv::always_secure(address)
            || ns
                && address >> 28 == 1
                && self
                    .periph
                    .qmi
                    .as_ref()
                    .is_some_and(|q| !q.allowed_for(address, true))
        {
            return Err(BusError::Refused { address });
        }
        Ok(())
    }

    fn coprocessor_tick(&self) -> Option<u64> {
        Some(self.tick.0)
    }
    fn core_id(&self, ctx: &Ctx) -> Option<usize> {
        Some(self.local.core(ctx).core_id as usize)
    }
    fn read_words_fast(&mut self, _ctx: &Ctx, addr: u32, out: &mut [u32]) -> bool {
        if WATCH && self.periph.sysctrl.clocks.bus_until > self.tick.0 {
            return false;
        }
        debug_assert!(addr.is_multiple_of(4) && (1..=16).contains(&out.len()));
        // Only nibble 2 selects SRAM. ROM and XIP may require QMI handling.
        if addr >> 28 != 2 {
            return false;
        }
        let memory = self.bus.sram();
        let offset = addr.wrapping_sub(memory.base()) as usize;
        let len = 4 * out.len();
        let Some(bytes) = memory.as_slice().get(offset..offset.saturating_add(len)) else {
            return false;
        };
        for (word, src) in out.iter_mut().zip(bytes.as_chunks::<4>().0) {
            *word = u32::from_le_bytes(*src);
        }
        true
    }

    fn write_words_fast(&mut self, ctx: &Ctx, addr: u32, words: &[u32]) -> bool {
        if WATCH && self.periph.sysctrl.clocks.bus_until > self.tick.0 {
            return false;
        }
        debug_assert!(addr.is_multiple_of(4) && (1..=16).contains(&words.len()));
        // Only nibble 2 selects SRAM. ROM and XIP may require QMI handling.
        if addr >> 28 != 2 {
            return false;
        }
        let memory = self.bus.sram_mut();
        let offset = addr.wrapping_sub(memory.base()) as usize;
        let len = 4 * words.len();
        if memory.is_read_only() {
            return false;
        }
        let Some(bytes) = memory
            .as_mut_slice()
            .get_mut(offset..offset.saturating_add(len))
        else {
            return false;
        };
        for (dst, word) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(words) {
            *dst = word.to_le_bytes();
        }
        // Contiguous writes touch exactly the granules in this span, with
        // the same writer exempt from clearing throughout.
        self.observe_core_write(self.local.core(ctx).core_id, addr, len as u32);
        true
    }

    #[inline(always)]
    fn probe_words(
        &self,
        ctx: &Ctx,
        addr: u32,
        count: u32,
        kind: BusAccessKind,
    ) -> Result<(), BusError> {
        if addr.is_multiple_of(4)
            && let Some(memory) = self.bus.memory_for_address(addr)
            && u64::from(addr.wrapping_sub(memory.base())) + 4 * u64::from(count)
                <= memory.size() as u64
            && (kind == BusAccessKind::Read || !memory.is_read_only())
        {
            return Ok(());
        }
        self.probe_words_slow(ctx, addr, count, kind)
    }

    /// Mirrors the access paths below: memory first (an alignment error
    /// there is final), then MMIO routing of the containing word.
    fn probe(
        &self,
        ctx: &Ctx,
        address: u32,
        width: AccessWidth,
        kind: BusAccessKind,
    ) -> Result<(), BusError> {
        if matches!(address & 0xffff8000, 0x400c8000 | 0x400d0000 | 0x50500000)
            || address >> 28 == 1
        {
            let ns = self.xip_permission(ctx, address)?;
            if address >> 28 == 1
                && let Some(q) = &self.periph.qmi
            {
                return Self::probe_xip(q, address, width, kind, ns);
            }
        }
        if kind == BusAccessKind::Read && !address.is_multiple_of(mimop::bus::width_bytes(width)) {
            return Err(BusError::Alignment { address, width });
        }
        match BusAccessor::<Ctx>::probe(&*self.bus, ctx, address, width, kind) {
            Ok(()) => return Ok(()),
            Err(e @ BusError::Alignment { .. }) => return Err(e),
            Err(_) => {}
        }
        if kind == BusAccessKind::Write && address < bootrom::ROM_SIZE as u32 {
            return Ok(());
        }
        if kind == BusAccessKind::Write
            && width != AccessWidth::Word
            && address & !0x7c != 0xe0000000
            && matches!(decode_mmio(address), MmioRegion::Ppb)
        {
            return Err(BusError::Refused { address });
        }
        self.check_peripheral_access(ctx, io_address(address), kind == BusAccessKind::Write)?;
        if self.mmio_routable(address & !3) {
            Ok(())
        } else {
            Err(BusError::Unmapped { address })
        }
    }

    #[inline(always)]
    fn read8(&mut self, ctx: &Ctx, address: u32) -> Result<u8, BusError> {
        if WATCH && self.periph.sysctrl.clocks.bus_until > self.tick.0 {
            self.check_bus(ctx, address)?;
        }
        if let Some(value) = self.bus.read8_memory(address) {
            Ok(value)
        } else {
            self.read8_slow(ctx, address)
        }
    }

    #[inline(always)]
    fn read16(&mut self, ctx: &Ctx, address: u32) -> Result<u16, BusError> {
        if WATCH && self.periph.sysctrl.clocks.bus_until > self.tick.0 {
            self.check_bus(ctx, address)?;
        }
        if let Some(value) = self.bus.read16_memory(address) {
            Ok(value)
        } else {
            self.read16_slow(ctx, address)
        }
    }

    /// The MPU decorator has already checked execute permission.
    #[inline(always)]
    fn fetch16(&mut self, ctx: &Ctx, address: u32) -> Result<u16, BusError> {
        self.read16(ctx, address)
    }

    #[inline(always)]
    fn fetch16_fast(&self, _ctx: &Ctx, address: u32) -> Option<u16> {
        if WATCH && self.periph.sysctrl.clocks.bus_until > self.tick.0 {
            return None;
        }
        // Parked lines are resolved at window refill or through the checked bus.
        self.bus.read16_memory(address)
    }

    #[inline(always)]
    fn read32(&mut self, ctx: &Ctx, address: u32) -> Result<u32, BusError> {
        if WATCH && self.periph.sysctrl.clocks.bus_until > self.tick.0 {
            self.check_bus(ctx, address)?;
        }
        if let Some(value) = self.bus.read32_memory(address) {
            Ok(value)
        } else {
            self.read32_slow(ctx, address)
        }
    }

    #[inline(always)]
    fn activate_lazy_fp(
        &mut self,
        ctx: &Ctx,
        address: u32,
        owner: mimop::bus::LazyFpOwner,
    ) -> Result<(), BusError> {
        let local = self.local.core_mut(ctx);
        crate::sysexc::activate_vlstm(local.scs, local.nvic, address, owner);
        Ok(())
    }
    #[inline(always)]
    fn read_sysreg32(&mut self, ctx: &Ctx, address: u32) -> Result<u32, BusError> {
        let scs = &self.local.core(ctx).scs;
        match address {
            0xE000_ED88 => Ok(scs.effective_cpacr()),
            0xE000_ED8C => Ok(scs.nsacr()),
            0xE000_EF34 => Ok(scs.effective_fpccr()),
            0xE000_ED14 | 0xE000_EF38 | 0xE000_EF3C if scs.non_secure() => {
                Ok(scs.ns_read(address & 0xFFF))
            }
            0xE000_ED14 | 0xE000_EF38 | 0xE000_EF3C => Ok(scs.read(address & 0xFFF)),
            0xE002_EF34 => Ok(scs.ns_read(address & 0xFFF)),
            _ => self.read32(ctx, address),
        }
    }

    #[inline(always)]
    fn write8(&mut self, ctx: &Ctx, address: u32, value: u8) -> Result<(), BusError> {
        if WATCH && self.periph.sysctrl.clocks.bus_until > self.tick.0 {
            self.check_bus(ctx, address)?;
        }
        if self.bus.write8_memory(address, value) {
            self.observe_core_write(self.local.core(ctx).core_id, address, 1);
            Ok(())
        } else {
            self.write8_slow(ctx, address, value)
        }
    }

    #[inline(always)]
    fn write16(&mut self, ctx: &Ctx, address: u32, value: u16) -> Result<(), BusError> {
        if WATCH && self.periph.sysctrl.clocks.bus_until > self.tick.0 {
            self.check_bus(ctx, address)?;
        }
        if self.bus.write16_memory(address, value) {
            self.observe_core_write(self.local.core(ctx).core_id, address, 2);
            Ok(())
        } else {
            self.write16_slow(ctx, address, value)
        }
    }

    #[inline(always)]
    fn write32(&mut self, ctx: &Ctx, address: u32, value: u32) -> Result<(), BusError> {
        if WATCH && self.periph.sysctrl.clocks.bus_until > self.tick.0 {
            self.check_bus(ctx, address)?;
        }
        if self.bus.write32_memory(address, value) {
            self.observe_core_write(self.local.core(ctx).core_id, address, 4);
            Ok(())
        } else {
            self.write32_slow(ctx, address, value)
        }
    }

    /// LDREX family: a plain read, then the global monitor records (on
    /// SRAM) or drops (elsewhere) this core's reservation. A faulting read
    /// leaves the monitor untouched.
    fn read_exclusive(
        &mut self,
        ctx: &Ctx,
        address: u32,
        width: AccessWidth,
    ) -> Result<u32, BusError> {
        let value = match width {
            AccessWidth::Byte => self.read8(ctx, address)? as u32,
            AccessWidth::HalfWord => self.read16(ctx, address)? as u32,
            AccessWidth::Word => self.read32(ctx, address)?,
        };
        self.monitor.exclusive_read(
            self.local.core(ctx).core_id,
            address,
            mimop::bus::width_bytes(width) as u8,
        );
        Ok(value)
    }

    /// STREX family (local monitor already passed): the global monitor
    /// decides. A passing write commits through the ordinary write path
    /// (which snoops it against the other core); a failing SRAM write is
    /// shot down; outside SRAM the data is written but failure is
    /// reported (datasheet §2.1.6.2). An access that would fault is
    /// rejected before the monitor changes state.
    fn write_exclusive(
        &mut self,
        ctx: &Ctx,
        address: u32,
        width: AccessWidth,
        value: u32,
    ) -> Result<bool, BusError> {
        BusAccessor::<Ctx>::probe(self, ctx, address, width, BusAccessKind::Write)?;
        let size = mimop::bus::width_bytes(width) as u8;
        let verdict = self
            .monitor
            .exclusive_write(self.local.core(ctx).core_id, address, size);
        if verdict == ExclusiveWrite::ShotDown {
            return Ok(false);
        }
        match width {
            AccessWidth::Byte => self.write8(ctx, address, value as u8)?,
            AccessWidth::HalfWord => self.write16(ctx, address, value as u16)?,
            AccessWidth::Word => self.write32(ctx, address, value)?,
        }
        Ok(verdict == ExclusiveWrite::Pass)
    }
}

#[cfg(test)]
#[path = "system/dma_errata_tests.rs"]
mod dma_errata_tests;

#[cfg(test)]
#[path = "system/uart_irq_tests.rs"]
mod uart_irq_tests;

#[path = "system/pwm_adc_tests.rs"]
#[cfg(test)]
mod pwm_adc_tests;
#[cfg(test)]
#[path = "system/spi_i2c_tests.rs"]
mod spi_i2c_tests;

#[cfg(test)]
mod tests {
    mod clock_gates;
    mod gpio_irq;
    mod gpio_overrides;
    mod pio_v1;
    mod resus;
    mod trng;

    mod dma_pwm;

    #[test]
    fn qmi_aux_dma_tx_reaches_external_flash() {
        use super::*;
        let mut sys = Rp2350System::new();
        sys.periph.qmi = Some(crate::qmi::Qmi::with_flash(sys.flash_chip()));
        sys.periph.qmi.as_mut().unwrap().write_mapped(
            &mut sys.bus,
            0,
            5,
            mimop::components::spi_nor::LineLevels::default(),
        );
        assert!(dreq_asserted(&sys.periph, 50));
        let mut dma_bus = sys.make_dma_bus();
        assert!(dma_bus.write32(0x5050_0004, 0x0010_0006));
        sys.periph.qmi.as_mut().unwrap().write_mapped(
            &mut sys.bus,
            0,
            1,
            mimop::components::spi_nor::LineLevels::default(),
        );
        assert!(sys.periph.qmi.as_ref().unwrap().flash.write_enabled());
    }

    #[test]
    fn dma_bus_fault_visible_through_mmio_and_saved_state() {
        use mimop::fault::DmaBusErrorKind;
        use mimop::state::SaveState;
        let mut sys = super::Rp2350System::new();
        sys.dma
            .write_reg(0x10, 1 | (63 << 17) | (1 << 23), super::WriteKind::Normal);
        sys.dma.write_reg(8, 5, super::WriteKind::Normal);
        sys.dma
            .write_reg(0x3c, 0x2000_0100, super::WriteKind::Normal);
        assert_ne!(sysbus_read32(&mut sys, 0x5000_000c) & (1 << 26), 0);
        sys.dma.inject_bus_error(0, DmaBusErrorKind::Write).unwrap();
        assert_eq!(
            sysbus_read32(&mut sys, 0x5000_000c) & ((1 << 31) | (1 << 29) | (1 << 26)),
            (1 << 31) | (1 << 29)
        );
        assert_eq!(sysbus_read32(&mut sys, 0x5000_0400), 1);
        assert_eq!(sysbus_read32(&mut sys, 0x5000_0008), 5);
        let saved = sys.save_state().unwrap();
        let mut restored = super::Rp2350System::new();
        restored.restore_state(&saved).unwrap();
        assert_eq!(
            sysbus_read32(&mut restored, 0x5000_000c),
            sysbus_read32(&mut sys, 0x5000_000c)
        );
    }
    #[test]
    fn dma_classifier_matches_bus_escape() {
        for (read, write, size) in [
            (0x2000_0100, 0x2000_0200, 4),
            (0x5020_0020, 0x2000_0200, 1),
            (0x5020_0021, 0x2000_0200, 1),
            (0x2000_0100, 0x5020_0010, 1),
            (0x2000_0100, 0x5020_001d, 1),
            (0x5020_0010, 0x2000_0200, 4),
            (0x2000_0100, 0x5020_0020, 4),
            (0x2000_0100, 0x5020_000c, 4),
            (0x2000_0100, 0x4007_0000, 1),
            (0x2000_0100, 0x5060_0004, 4),
        ] {
            let mut sys = Rp2350System::new();
            sys.dma.write_reg(0, read, WriteKind::Normal);
            sys.dma.write_reg(4, write, WriteKind::Normal);
            sys.dma.write_reg(8, 2, WriteKind::Normal);
            let size_bits = match size {
                1 => 0,
                2 => 1,
                _ => 2,
            };
            sys.dma
                .write_reg(12, 1 | (size_bits << 2) | (0x3f << 17), WriteKind::Normal);
            let (ch, transfer) = sys.dma.peek_transfer_with(|_| false).unwrap();
            let local = dma_transfer_stays_local(&sys.bus, &sys.periph, &sys.dma, ch, &transfer);
            let outcome = sys.step_dma();
            assert!(outcome.transferred, "{read:#x} -> {write:#x}");
            assert_eq!(
                local, !outcome.escape,
                "{read:#x} -> {write:#x}, size={size}"
            );
        }
    }

    #[test]
    fn dma_wrong_direction_pio_fifo_accesses_escape() {
        let sys = Rp2350System::new();
        for base in [PIO0_BASE, PIO1_BASE, PIO2_BASE] {
            assert!(!dma_access_stays_local(&sys.periph, base + PIO_TXF0, false));
            assert!(!dma_access_stays_local(&sys.periph, base + PIO_RXF0, true));
            assert!(dma_access_stays_local(&sys.periph, base + PIO_RXF0, false));
            assert!(dma_access_stays_local(&sys.periph, base + PIO_TXF0, true));
        }
    }

    #[test]
    fn selected_dreq_matches_reference_word() {
        let mut sys = Rp2350System::new();
        for variant in 0..8u32 {
            if variant & 1 != 0 {
                sys.periph.pio0.fifo[0].tx_push(variant);
            }
            if variant & 2 != 0 {
                sys.periph.pio1.fifo[1].rx_push(variant);
            }
            if variant & 4 != 0 {
                sys.periph.pio2.fifo[2].tx_push(variant);
            }
            let word = sys.assemble_dreq();
            for treq in 0..64u8 {
                assert_eq!(
                    dreq_asserted(&sys.periph, treq),
                    word & (1u64 << treq) != 0,
                    "variant={variant}, treq={treq}"
                );
            }
        }
    }

    use super::*;
    use crate::cpu::state::ExecMode;

    fn test_bus<'a>(sys: &'a mut Rp2350System, effects: &'a mut BusEffects) -> SystemBus<'a> {
        SystemBus {
            bus: &mut sys.bus,
            periph: &mut sys.periph,
            dma: &mut sys.dma,
            monitor: &mut sys.global_monitor,
            tick: sys.current_tick,
            local: CoreBusBinding {
                arm_privileged: Some(true),
                nvic: &mut sys.nvic0,
                scs: &mut sys.scs0,
                irq_mask: crate::nvic::IrqMask::default(),
                core_id: 0,
            },
            effects,
        }
    }

    // RP2350 §2.1.5. APB scratch, compare, alarm, DMA and SIO interpolator accumulator.
    #[test]
    fn narrow_bus_words() {
        let mut sys = Rp2350System::new();
        sys.periph.qmi = Some(crate::qmi::Qmi::default());
        let mut effects = BusEffects::default();
        let mut bus = test_bus(&mut sys, &mut effects);
        for base in [
            0x400d_800c,
            0x400a_800c,
            0x400b_0010,
            0x5000_0040,
            0xd000_0080,
        ] {
            bus.write8(&(), base + 3, 0xa5).unwrap();
            assert_eq!(bus.read32(&(), base).unwrap(), 0xa5a5_a5a5, "{base:#x}");
            bus.write16(&(), base + 2, 0xf00d).unwrap();
            assert_eq!(bus.read32(&(), base).unwrap(), 0xf00d_f00d, "{base:#x}");
        }
        // An implicit POP read would replace the accumulator with lane feedback.
        bus.write8(&(), 0xd000_0095, 0).unwrap();
        assert_eq!(bus.read32(&(), 0xd000_0080).unwrap(), 0xf00d_f00d);
        for addr in [0x4006_000c, 0x400d_0034] {
            bus.write8(&(), addr + 2, 0xa5).unwrap();
            let got = bus.read32(&(), addr).unwrap();
            bus.write32(&(), addr, 0xa5a5_a5a5).unwrap();
            assert_eq!(got, bus.read32(&(), addr).unwrap());
        }
        bus.write8(&(), 0x400c_c000, 1).unwrap();
        assert_eq!(bus.read32(&(), 0x400c_8000).unwrap() & 3, 1);

        for base in [0x400d_800c, 0x400a_800c, 0x5000_0040] {
            for (alias, expected) in [
                (0, 0x0012_0000),
                (0x1000, 0xffed_ffff),
                (0x2000, 0xffff_ffff),
                (0x3000, 0xffed_ffff),
            ] {
                bus.write32(&(), base, u32::MAX).unwrap();
                bus.write8(&(), base + 0x4002 + alias, 0x12).unwrap();
                assert_eq!(bus.read32(&(), base).unwrap(), expected);
            }
        }
        bus.write32(&(), 0xe000_e400, 0x1010_1010).unwrap();
        bus.write8(&(), 0xe000_e401, 0x70).unwrap();
        assert_eq!(bus.read32(&(), 0xe000_e400).unwrap(), 0x1010_7010);
    }

    #[test]
    fn data_access_memory_edges() {
        let (mut actual, mut reference) = (Rp2350System::new(), Rp2350System::new());
        for sys in [&mut actual, &mut reference] {
            for index in 0..3 {
                let memory = match index {
                    0 => sys.bus.rom_mut(),
                    1 => sys.bus.xip_mut(),
                    _ => sys.bus.sram_mut(),
                };
                let bytes = [index as u8, 0x12, 0x34, 0x56];
                memory.load(memory.base(), &bytes);
                memory.load(memory.base() + memory.size() as u32 - 4, &bytes);
            }
        }
        let (mut ae, mut re) = (BusEffects::default(), BusEffects::default());
        let mut a = test_bus(&mut actual, &mut ae);
        let mut r = test_bus(&mut reference, &mut re);
        let mut addresses = vec![
            0xd000_0000,
            0xd000_0014,
            0xd000_0054,
            0xd000_0058,
            0xe000_ed14,
            0x3000_0000,
            0xffff_fffc,
        ];
        for memory in [a.bus.rom(), a.bus.xip(), a.bus.sram()] {
            let base = memory.base();
            let end = base + memory.size() as u32;
            addresses.extend(base..base + 4);
            addresses.extend(end - 4..=end);
        }
        for addr in addresses {
            macro_rules! compare_access {
                ($read:ident, $ref_read:ident, $write:ident, $ref_write:ident, $value:expr) => {{
                    *a.effects = BusEffects::default();
                    *r.effects = BusEffects::default();
                    assert_eq!(a.$read(&(), addr), r.$ref_read(&(), addr), "read {addr:#x}");
                    assert_eq!(a.effects, r.effects);
                    let reserved = if a.bus.sram().contains(addr) {
                        addr & !3
                    } else {
                        0x2000_0000
                    };
                    for bus in [&mut a, &mut r] {
                        *bus.effects = BusEffects::default();
                        assert!(bus.monitor.exclusive_read(1, reserved, 4));
                    }
                    assert_eq!(
                        a.$write(&(), addr, $value),
                        r.$ref_write(&(), addr, $value),
                        "write {addr:#x}"
                    );
                    assert_eq!(a.effects, r.effects);
                    assert_eq!(a.monitor, r.monitor);
                    for index in 0..3 {
                        assert!(
                            a.bus.memory(index).as_slice() == r.bus.memory(index).as_slice(),
                            "write {addr:#x}"
                        );
                    }
                }};
            }
            compare_access!(read8, read8_slow, write8, write8_slow, 0xab);
            compare_access!(read16, read16_slow, write16, write16_slow, 0xcdef);
            compare_access!(read32, read32_slow, write32, write32_slow, 0x87654321);
        }
    }

    #[test]
    fn fast_words_match_sram_and_monitor() {
        let mut sys = Rp2350System::new();
        let mut effects = BusEffects::default();
        let mut bus = test_bus(&mut sys, &mut effects);
        let base = bus.bus.sram().base();
        let end = base + bus.bus.sram().size() as u32;
        let words: [u32; 16] = std::array::from_fn(|i| 0x12345600 + i as u32);
        let replacement = words.map(|word| !word);
        for n in 1..=16 {
            for addr in [base + 12, end - 4 * n as u32] {
                for offset in [0, 16, 32, 48, 64, 80] {
                    bus.monitor.exclusive_read(0, addr, 4);
                    bus.monitor.exclusive_read(1, base + offset, 4);
                    let before = bus.monitor.clone();
                    bus.probe_words(&(), addr, n as u32, BusAccessKind::Write)
                        .unwrap();
                    for (i, &word) in words[..n].iter().enumerate() {
                        bus.write32(&(), addr + 4 * i as u32, word).unwrap();
                    }
                    let expected = bus.monitor.clone();
                    *bus.monitor = before;
                    let mut out = [0; 16];
                    bus.probe_words(&(), addr, n as u32, BusAccessKind::Read)
                        .unwrap();
                    assert!(bus.read_words_fast(&(), addr, &mut out[..n]));
                    assert_eq!(out[..n], words[..n]);
                    assert!(bus.write_words_fast(&(), addr, &replacement[..n]));
                    assert_eq!(*bus.monitor, expected);
                    for (i, &word) in replacement[..n].iter().enumerate() {
                        assert_eq!(bus.read32(&(), addr + 4 * i as u32), Ok(word));
                    }
                }
            }
        }
    }

    #[test]
    fn fast_words_decline_without_partial_effects() {
        let mut sys = Rp2350System::new();
        let mut effects = BusEffects::default();
        sys.periph.qmi = Some(crate::qmi::Qmi::with_flash(sys.flash_chip()));
        let mut bus = test_bus(&mut sys, &mut effects);
        let end = bus.bus.sram().base() + bus.bus.sram().size() as u32;
        bus.monitor.exclusive_read(1, end - 4, 4);
        let before = bus.monitor.clone();
        for addr in [
            end - 4,
            bus.bus.rom().base(),
            bus.bus.xip().base(),
            0x1800_0000,
            0xd000_0000,
            0xe000_ed90,
        ] {
            let mut out = [7; 2];
            assert!(!bus.read_words_fast(&(), addr, &mut out));
            assert_eq!(out, [7; 2]);
            assert!(!bus.write_words_fast(&(), addr, &[1, 2]));
        }
        assert_eq!(bus.read32(&(), end - 4), Ok(0));
        assert_eq!(*bus.monitor, before);
        for kind in [BusAccessKind::Read, BusAccessKind::Write] {
            assert_eq!(
                bus.probe_words(&(), end - 4, 2, kind),
                bus.probe(&(), end, AccessWidth::Word, kind)
            );
        }
    }

    #[test]
    fn fast_words_require_mpu_bypass() {
        use mimop::bus::CpuAccessMode;
        let mut sys = Rp2350System::new();
        let mut effects = BusEffects::default();
        for enabled in [false, true] {
            let mut mpu = Mpu::new();
            mpu.write(4, u32::from(enabled));
            let inner = test_bus(&mut sys, &mut effects);
            let addr = inner.bus.sram().base();
            let mut bus = MpuCheckedBus::new(inner, &mut mpu, true, false);
            assert_eq!(bus.write_words_fast(&(), addr, &[1, 2]), !enabled);
            assert_eq!(bus.read_words_fast(&(), addr, &mut [0; 2]), !enabled);
            if enabled {
                assert!(bus.probe_words(&(), addr, 2, BusAccessKind::Read).is_err());
            }
            bus.set_access_mode(CpuAccessMode::VectorTable);
            assert!(bus.read_words_fast(&(), addr, &mut [0; 2]));
        }
    }

    #[test]
    fn probe_words_matches_individual_probes() {
        let mut sys = Rp2350System::new();
        let mut effects = BusEffects::default();
        let bus = test_bus(&mut sys, &mut effects);
        let mut edges = vec![0xd000_0000, 0xe000_ed90, 0x8000_0000, u32::MAX];
        for memory in [bus.bus.rom(), bus.bus.xip(), bus.bus.sram()] {
            edges.extend([memory.base(), memory.base() + memory.size() as u32]);
        }
        let mut seed = 0x31415926u32;
        for edge in edges {
            for count in 1..=17 {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let near = edge.wrapping_add(seed % 96).wrapping_sub(68);
                for addr in [edge, edge.wrapping_sub(4), near, near & !3] {
                    for kind in [BusAccessKind::Read, BusAccessKind::Write] {
                        let expected = (0..count).try_for_each(|i| {
                            bus.probe(&(), addr.wrapping_add(4 * i), AccessWidth::Word, kind)
                        });
                        assert_eq!(
                            bus.probe_words(&(), addr, count, kind),
                            expected,
                            "{addr:#x} {count} {kind:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn internal_scb_reads_match_bus_on_both_cores_and_mpu_modes() {
        let mut sys = Rp2350System::new();
        for core in 0..2 {
            let scs = if core == 0 {
                &mut sys.scs0
            } else {
                &mut sys.scs1
            };
            scs.write(0xd14, 1 << (core + 3));
            scs.write(0xd88, 0x00f0_0000);
            scs.write(0xf34, crate::scs::fpccr::S | crate::scs::fpccr::ASPEN);
            scs.write(0xf38, 0x2000_0200 + core * 0x100);
            scs.write(0xf3c, 0x0240_0000);
        }
        for core in 0..2 {
            for enabled in [false, true] {
                for privileged in [false, true] {
                    for negative in [false, true] {
                        for mode in [
                            mimop::bus::CpuAccessMode::Current,
                            mimop::bus::CpuAccessMode::Unprivileged,
                            mimop::bus::CpuAccessMode::LazyFp {
                                privileged: false,
                                negative_priority: true,
                            },
                        ] {
                            let mut effects = BusEffects::default();
                            let (nvic, scs, mpu) = if core == 0 {
                                (&mut sys.nvic0, &mut sys.scs0, &mut sys.mpu0)
                            } else {
                                (&mut sys.nvic1, &mut sys.scs1, &mut sys.mpu1)
                            };
                            mpu.write(0xd94 - 0xd90, u32::from(enabled));
                            let sys_bus = SystemBus {
                                bus: &mut sys.bus,
                                periph: &mut sys.periph,
                                dma: &mut sys.dma,
                                monitor: &mut sys.global_monitor,
                                tick: sys.current_tick,
                                local: CoreBusBinding {
                                    arm_privileged: Some(true),
                                    nvic,
                                    scs,
                                    irq_mask: Default::default(),
                                    core_id: core,
                                },
                                effects: &mut effects,
                            };
                            let mut checked =
                                MpuCheckedBus::new(sys_bus, mpu, privileged, negative);
                            checked.set_access_mode(mode);
                            for address in [
                                0xE000_ED14,
                                0xE000_ED88,
                                0xE000_EF34,
                                0xE000_EF38,
                                0xE000_EF3C,
                            ] {
                                let internal = checked.read_sysreg32(&(), address);
                                let external = checked.read32(&(), address);
                                if mode == mimop::bus::CpuAccessMode::Unprivileged {
                                    assert!(internal.is_ok());
                                    assert_eq!(
                                        external,
                                        Err(BusError::PrivilegeViolation { address })
                                    );
                                    continue;
                                }
                                assert_eq!(internal, external);
                                assert!(checked.inner().effects.mmio_accessed);
                                checked.inner_mut().effects.mmio_accessed = false;
                                assert!(checked.read_sysreg32(&(), address).is_ok());
                                assert!(!checked.inner().effects.mmio_accessed);
                            }
                        }
                    }
                }
            }
        }
    }

    const CACHE_SLOTS: usize = 1024;
    pub(super) const BUILD_PC: u32 = 0x2000_0000;

    pub(super) fn limited_cache_system(remaining: usize, code: &[u16], dual: bool) -> Rp2350System {
        let mut sys = Rp2350System::new();
        let CpuCore::Arm(state) = &mut sys.core0 else {
            unreachable!()
        };
        state.set_pc(BUILD_PC);
        sys.gpio_dirty = false;
        let bytes: Vec<_> = code.iter().flat_map(|hw| hw.to_le_bytes()).collect();
        sys.bus.sram_mut().load(BUILD_PC, &bytes);
        if dual {
            sys.launch_core1(BUILD_PC + 0x101, 0x2008_0000, BUILD_PC);
        }
        // A single unrelated slot keeps the test independent of the cache index.
        let mut block = [1, 0x30].repeat(MAX_BLOCK_INSNS);
        for i in remaining..CACHE_SLOTS {
            block[0] = i as u8;
            sys.block_cache.validated(0x1000_0040, &block).unwrap();
        }
        sys
    }

    fn compare_execution(sys: &Rp2350System, reference: &Rp2350System) {
        let tick = sys.current_tick.0;
        assert_eq!(sys.current_tick, reference.current_tick);
        assert_eq!(sys.bus.sram().as_slice(), reference.bus.sram().as_slice());
        for (a, b) in [
            (&sys.core0, &reference.core0),
            (&sys.core1, &reference.core1),
        ] {
            assert_eq!(format!("{a:?}"), format!("{b:?}"), "tick {tick}");
        }
        assert_eq!(
            format!("{:?}", sys.profile),
            format!("{:?}", reference.profile)
        );
    }

    fn check_refusal(make: impl Fn() -> Rp2350System) -> Rp2350System {
        let mut reference = make();
        let mut sys = make();
        for tick in 1..=40 {
            assert!(reference.step_one());
            if tick > 1 {
                sys = make();
            }
            sys.run_until(Tick(tick));
            assert_eq!(sys.current_tick, Tick(tick));
            compare_execution(&sys, &reference);
        }
        assert!(sys.block_cache.refusals() > 0);
        assert!(!sys.block_cache.refusal_pending());
        sys
    }

    #[test]
    fn build_refusal_mid_chain() {
        let sys = check_refusal(|| limited_cache_system(1, &[0x3001; 64], false));
        assert_eq!(sys.block_ticks(), 16);
    }

    #[test]
    fn refusal_keeps_straight_line_probes_on_block_boundaries() {
        let mut sys = limited_cache_system(1, &[0x3001; 64], false);
        let end = MAX_BLOCK_INSNS as u64 + 4;
        assert!(sys.run_single_quiet::<false, false, true, false, false>(0, Tick(end)));
        assert!(sys.block_cache.refusals() > 0);
        let next = end + sys.chain_probes[0].countdown;
        assert_eq!(sys.block_cache.fresh_validations(), 1);
        assert_eq!(next, 2 * MAX_BLOCK_INSNS as u64);

        let ticks = 2 * CACHE_SLOTS * MAX_BLOCK_INSNS;
        let mut sys = limited_cache_system(CACHE_SLOTS, &vec![0x3001; ticks], false);
        sys.run_until(Tick(ticks as u64));
        assert_eq!(sys.current_tick, Tick(ticks as u64));
        assert!(sys.block_cache.refusals() > 0);
        assert_eq!(
            sys.block_cache.built_instructions(),
            (CACHE_SLOTS * MAX_BLOCK_INSNS) as u64
        );
        for i in 0..ticks {
            if !i.is_multiple_of(MAX_BLOCK_INSNS) {
                assert!(
                    sys.block_cache.lookup(BUILD_PC + 2 * i as u32).is_none(),
                    "instruction {i}"
                );
            }
        }
    }

    #[test]
    fn build_refusal_at_loop_head() {
        let sys = check_refusal(|| {
            let mut sys = limited_cache_system(0, &[0x3001, 0x3101, 0xe7fc], false);
            let CpuCore::Arm(state) = &mut sys.core0 else {
                unreachable!()
            };
            state.set_pc(BUILD_PC + 2);
            sys.block_cache.fill(BUILD_PC + 2, &[1, 0x31, 0xfc, 0xe7]);
            sys
        });
        assert!(sys.block_ticks() > 0);
        assert!(sys.block_cache.lookup(BUILD_PC).is_none());
    }

    #[test]
    fn build_refusal_after_rewrite() {
        check_refusal(|| {
            let mut sys = limited_cache_system(0, &[0x3001, 0xe7fd], false);
            sys.block_cache.fill(BUILD_PC, &[1, 0x30, 0xfd, 0xe7]);
            sys.bus.sram_mut().load(BUILD_PC, &[2, 0x30]);
            sys
        });
    }

    #[test]
    fn build_refusal_in_dual_quantum() {
        for trailer in [false, true] {
            let sys = check_refusal(|| {
                let code = [0x3001u16, 0x6008, 0xe7fc];
                let mut sys = limited_cache_system(0, &code, true);
                let CpuCore::Arm(state) = &mut sys.core0 else {
                    unreachable!()
                };
                state.r[1] = BUILD_PC + 0x200;
                sys.bus
                    .sram_mut()
                    .load(BUILD_PC + 0x100, &[1, 0x31, 0xfd, 0xe7]);
                if trailer {
                    sys.block_cache
                        .fill(BUILD_PC, &code.map(u16::to_le_bytes).concat());
                }
                sys
            });
            assert_eq!(sys.dual_quantum_rollbacks() > 0, trailer);
            assert!(sys.block_cache.refusals() <= 2);
        }
    }

    #[test]
    fn build_refusal_after_short_dual_commit() {
        // Only the suffix is cached. The next probe must wait beyond this window.
        let mut sys = limited_cache_system(0, &[0x3001, 0x3101, 0xe7fc], true);
        let CpuCore::Arm(state) = &mut sys.core0 else {
            unreachable!()
        };
        state.set_pc(BUILD_PC + 2);
        sys.block_cache.fill(BUILD_PC + 2, &[1, 0x31, 0xfc, 0xe7]);
        sys.bus.sram_mut().load(BUILD_PC + 0x100, &[0xfe, 0xe7]);
        sys.block_cache.fill(BUILD_PC + 0x100, &[0xfe, 0xe7]);
        sys.run_until(Tick(16));
        assert_eq!(sys.dual_quantum_ticks(), 2);
        assert_eq!(sys.block_cache.refusals(), 2);
    }

    #[test]
    fn chain_must_pay_for_each_validated_block() {
        // Calls to an empty function make two blocks for two instructions.
        // The SIO load ends each chain.
        const CALLS: usize = 8;
        for (body, pays) in [(0, false), (24, true)] {
            let mut code = Vec::new();
            for i in 0..CALLS {
                code.extend(forward_bl(2 * (CALLS - i - 1) + 2));
            }
            code.extend([0x6808, 0x4710]);
            code.extend(vec![0x3001; body]);
            code.push(0x4770);
            let mut sys = limited_cache_system(CACHE_SLOTS, &code, false);
            let cpu = f3_state_mut(&mut sys, 0);
            cpu.r[1] = 0xd000_0000;
            cpu.r[2] = BUILD_PC | 1;
            let calls = (CALLS * (body + 2)) as u64;
            sys.run_single_quiet::<false, false, true, false, false>(0, Tick(calls + 6));
            assert_eq!(sys.block_ticks(), calls);
            assert_eq!(sys.chain_probes[0].slot_retries != 0, pays);
        }
    }

    #[test]
    fn deferred_refusal_after_exit() {
        let mut sys = limited_cache_system(0, &[0x3401, 0x4718, 0xe7fe], false);
        f3_state_mut(&mut sys, 0).r[3] = 0xf000_0001;
        sys.block_cache.fill(BUILD_PC, &[1, 0x34, 0x18, 0x47]);
        assert!(sys.block_cache.validated(0, &[]).is_none());
        sys.run_single_quiet::<false, false, true, false, false>(0, Tick(16));
        assert_eq!(sys.block_ticks(), 1);
        assert!(sys.block_cache.refusal_pending());
        f3_state_mut(&mut sys, 0).set_pc(BUILD_PC + 4);
        sys.run_single_quiet::<false, false, true, false, false>(0, Tick(32));
        assert!(!sys.block_cache.refusal_pending());
    }

    #[test]
    fn short_dma_slot_settles_refusal() {
        let mut sys = limited_cache_system(0, &[0x6808, 0xe7fd], false);
        f3_state_mut(&mut sys, 0).r[1] = BUILD_PC + 0x800;
        sys.block_cache.fill(BUILD_PC, &[8, 0x68, 0xfd, 0xe7]);
        assert!(sys.block_cache.validated(0, &[]).is_none());
        program_ch0_m2m(
            &mut sys,
            BUILD_PC + 0x1000,
            BUILD_PC + 0x2000,
            128,
            CTRL_EN | CTRL_DATA_SIZE_WORD | CTRL_INCR_READ | CTRL_INCR_WRITE | CTRL_TREQ_UNPACED,
        );
        sys.run_single_quiet::<true, true, false, false, false>(0, Tick(16));
        assert_eq!(sys.block_ticks(), 0);
        assert!(!sys.block_cache.refusal_pending());
    }

    #[test]
    fn seeded_mixed_code_matches_steps_across_restore() {
        use mimop::state::SaveState;
        let mut seed = 0x562b_23d1u32;
        let mut random = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            seed >> 16
        };
        // R1 targets the immediate of the first ADDS. R2 is the loop entry.
        let mut code = vec![0x3001, 0x7008, 0x2800, 0xbf14, 0x3401, 0x3501];
        let calls = code.len();
        code.resize(calls + 32, 0);
        code.push(0x4710);
        for i in 0..16 {
            let at = calls + 2 * i;
            let bl = forward_bl(code.len() - at - 2);
            code[at..at + 2].copy_from_slice(&bl);
            for _ in 0..(random() % 4 + 24 * (i % 2) as u32) {
                code.push(0x3000 | (random() as u16 & 0xff));
            }
            code.push(0x4770);
        }
        for dual in [false, true] {
            let make = || {
                let mut sys = sweep_system(0, &code, dual);
                sys.scs0.write(0xd08, F3_VTOR);
                sys.bus
                    .sram_mut()
                    .load(F3_VTOR + 60, &(F3_HANDLER | 1).to_le_bytes());
                sys.bus.sram_mut().load(F3_HANDLER, &[1, 0x36, 0x70, 0x47]);
                enable_systick(&mut sys, 256);
                for core in 0..=usize::from(dual) {
                    let cpu = f3_state_mut(&mut sys, core);
                    cpu.reg.set_sp_main(0x2008_0000 - core as u32 * 0x10000);
                    cpu.r[1] = cpu.pc();
                }
                sys
            };
            let mut sys = make();
            let mut reference = make();
            for slice in 0..40 {
                let end = Tick(sys.current_tick.0 + 1 + u64::from(random() % 401));
                sys.run_until(end);
                assert_eq!(sys.current_tick, end);
                while reference.current_tick < end {
                    assert!(reference.step_one());
                }
                compare_execution(&sys, &reference);
                if slice == 19 {
                    assert!(sys.block_cache.refusals() > 0);
                    assert!(f3_state_mut(&mut sys, 0).r[6] > 0);
                    for system in [&mut sys, &mut reference] {
                        system.restore_state(&system.save_state().unwrap()).unwrap();
                    }
                }
            }
            assert!(sys.block_ticks() > 0);
        }
    }

    fn sweep_system(remaining: usize, code: &[u16], dual: bool) -> Rp2350System {
        let mut sys = limited_cache_system(remaining, code, false);
        if dual {
            sys.launch_core1(BUILD_PC + 0x30001, 0x2008_0000, BUILD_PC);
            sys.bus.sram_mut().load(
                BUILD_PC + 0x30000,
                &code
                    .iter()
                    .flat_map(|x| x.to_le_bytes())
                    .collect::<Vec<_>>(),
            );
        }
        for core in 0..=usize::from(dual) {
            let state = f3_state_mut(&mut sys, core);
            state.r[1] = BUILD_PC + 0x70000 + 4 * core as u32;
            state.r[2] = state.pc() | 1;
        }
        sys
    }

    // Forward BL offsets in halfwords, within the first 2 MiB.
    fn forward_bl(offset: usize) -> [u16; 2] {
        assert!(offset < 1 << 20);
        [
            0xf000 | (offset >> 11) as u16,
            0xf800 | (offset as u16 & 0x7ff),
        ]
    }

    fn check_build_bound(code: &[u16]) {
        const TICKS: u64 = 3_000_000;
        for dual in [false, true] {
            let mut sys = sweep_system(CACHE_SLOTS, code, dual);
            sys.run_until(Tick(TICKS));
            assert_eq!(sys.current_tick.0, TICKS);
            let cost = sys.block_cache.build_units() + 8 * sys.block_cache.fresh_validations();
            // Builds and retries each get ticks / 96. A third share covers
            // the last unpaid wait for these sweeps, including the cold start.
            let limit = CACHE_SLOTS as u64 * 180 + sys.block_ticks() + TICKS / 32;
            assert!(
                cost <= limit,
                "dual={dual} len={} cost={cost} limit={limit}",
                code.len()
            );
            assert!(sys.block_cache.refusals() > 0);
        }
    }

    #[test]
    fn call_sweep_build_bound() {
        const N: usize = 4096;
        for k in [1, 2, 5, 9] {
            let mut code = Vec::new();
            for i in 0..N {
                code.extend(forward_bl(2 * N + 1 + i * k - (2 * i + 2)));
            }
            code.push(0x4710);
            for _ in 0..N {
                code.extend(std::iter::repeat_n(0x3001, k - 1));
                code.push(0x4770);
            }
            check_build_bound(&code);
        }
    }

    #[test]
    fn straight_build_bound() {
        for pair in [[0x3001, 0x3001], [0x6808, 0x6008]] {
            let mut code = pair.repeat(16384);
            code.push(0x4710);
            check_build_bound(&code);
        }
    }

    #[test]
    fn fitting_loop_recovers_after_sweep() {
        let mut code = vec![0x3001; 32768 + 63];
        code.push(0xe7bf);
        let mut sys = sweep_system(CACHE_SLOTS, &code, false);
        sys.run_until(Tick(32768));
        assert!(sys.block_cache.refusals() > 0);
        let before = sys.block_ticks();
        sys.run_until(Tick(32768 + 3_000_000));
        assert!(sys.block_ticks() - before > 1_800_000);
    }

    #[test]
    fn block_budget_reserves_the_deadline_tail() {
        for (pio, spans) in [(false, 1), (true, 1), (true, 2)] {
            for budget in [MIN_CHAIN_BUDGET, MIN_CHAIN_BUDGET + 1] {
                let mut sys = Rp2350System::new();
                let pc = 0x2000_0000;
                sys.bus.sram_mut().load(pc, &0xe7feu16.to_le_bytes());
                let CpuCore::Arm(state) = &mut sys.core0 else {
                    unreachable!()
                };
                state.set_pc(pc);
                sys.gpio_dirty = false;
                let end = if pio {
                    sys.periph.pio0.clkdiv[0].int = budget as u16;
                    sys.periph.pio0.set_ctrl(1, Tick(0));
                    assert_eq!(pio_next_due(&sys.periph), budget);
                    let end = if spans == 1 { budget + 1 } else { budget * 2 };
                    assert!(sys.run_single_quiet::<true, false, true, false, false>(0, Tick(end)));
                    assert_eq!(pio_next_due(&sys.periph), budget * (spans + 1));
                    end
                } else {
                    assert!(
                        sys.run_single_quiet::<false, false, true, false, false>(0, Tick(budget))
                    );
                    budget
                };
                let attempted = end > MIN_CHAIN_BUDGET;
                assert_eq!(sys.block_cache.lookup(pc).is_some(), attempted);
                assert_eq!(sys.block_ticks(), if attempted { end - 1 } else { 0 });
            }
        }
    }

    #[test]
    fn block_chains_two_instruction_prologue() {
        let mut sys = Rp2350System::new();
        let pc = 0x2000_0000;
        sys.bus
            .sram_mut()
            .load(pc, &[1, 0x21, 1, 0x22, 1, 0x34, 0xfd, 0xe7]);
        let CpuCore::Arm(state) = &mut sys.core0 else {
            unreachable!()
        };
        state.set_pc(pc);
        sys.gpio_dirty = false;
        let end = MAX_BLOCK_INSNS as u64;
        assert!(sys.run_single_quiet::<false, false, true, false, false>(0, Tick(end)));
        assert!(sys.block_cache.lookup(pc + 4).unwrap().self_loop());
        assert_eq!(sys.block_ticks(), end - 1);
    }

    #[test]
    fn block_hops_are_bounded_per_backoff_round() {
        let mut sys = Rp2350System::new();
        let pc = 0x2000_0000;
        // One hop chain after entry, then one attempt per backoff round.
        let mut expected: Vec<_> = (0..=CHAIN_HOPS).map(|i| (1 << i) - 1).collect();
        let mut stride = CHAIN_CHUNK as usize;
        for _ in 0..3 {
            stride = stride * 2 + 1;
            expected.push(expected.last().unwrap() + stride);
        }
        let end = expected.last().unwrap() + MIN_CHAIN_BUDGET as usize + 1;
        // YIELD is rejected at every PC, so each new tag counts a miss.
        sys.bus
            .sram_mut()
            .load(pc, &[0x10, 0xbf].repeat(end + MAX_BLOCK_INSNS));
        let CpuCore::Arm(state) = &mut sys.core0 else {
            unreachable!()
        };
        state.set_pc(pc);
        sys.gpio_dirty = false;
        assert!(sys.run_single_quiet::<false, false, true, false, false>(0, Tick(end as u64)));
        assert_eq!(sys.block_ticks(), 0);
        let builds: Vec<_> = (0..end)
            .filter(|&i| sys.block_cache.lookup(pc + 2 * i as u32).is_some())
            .collect();
        assert_eq!(builds, expected);
    }

    #[test]
    fn block_probe_counts_the_chain_before_an_empty_successor() {
        let mut sys = Rp2350System::new();
        let pc = 0x2000_0000;
        // A BL and its leaf together pay for all four validations, YIELD
        // included, and justify retrying right after it.
        let mut code = vec![0xf000u16, 0xf802, 0xbf10, 0xe7fe];
        code.extend([0x3401; 30]);
        code.push(0x4770);
        let bytes: Vec<_> = code.into_iter().flat_map(u16::to_le_bytes).collect();
        sys.bus.sram_mut().load(pc, &bytes);
        let CpuCore::Arm(state) = &mut sys.core0 else {
            unreachable!()
        };
        state.set_pc(pc);
        sys.gpio_dirty = false;
        sys.chain_probes[0].stride = CHAIN_MAX_CHUNK;
        assert!(sys.run_single_quiet::<false, false, true, false, false>(0, Tick(56)));
        assert_eq!(sys.block_ticks(), 54);
        assert_eq!(sys.chain_probes[0].stride, CHAIN_CHUNK);
    }

    #[test]
    fn block_probe_bounds_consecutive_short_slots() {
        for first in [6, 12] {
            let mut sys = Rp2350System::new();
            let pc = 0x2000_0000;
            sys.bus.sram_mut().load(pc, &0xe7feu16.to_le_bytes());
            let CpuCore::Arm(state) = &mut sys.core0 else {
                unreachable!()
            };
            state.set_pc(pc);
            sys.gpio_dirty = false;
            assert!(sys.run_single_quiet::<false, false, true, false, false>(0, Tick(first)));
            assert_eq!(sys.block_ticks(), first - 1);
            // Both a short budget hit and a productive chain can precede continuous DMA.
            for end in first + 1..=first + 3 {
                assert!(sys.run_single_quiet::<false, false, true, false, false>(0, Tick(end)));
            }
            assert_eq!(sys.chain_probes[0].slot_retries, 0);
            assert_eq!(sys.chain_probes[0].countdown, CHAIN_CHUNK - 1);
        }
    }

    #[test]
    fn block_probe_counts_quiet_ticks_across_short_windows() {
        let mut sys = Rp2350System::new();
        let pc = 0x2000_0000;
        sys.bus.sram_mut().load(pc, &[1, 0x34].repeat(96));
        let CpuCore::Arm(state) = &mut sys.core0 else {
            unreachable!()
        };
        state.set_pc(pc);
        sys.gpio_dirty = false;
        // Four ticks cannot fund validation. Both seven-tick windows retire
        // six instructions, too few to reset the hop round.
        assert!(sys.run_single_quiet::<false, false, true, false, false>(0, Tick(4)));
        assert_eq!(sys.chain_probes[0].countdown, CHAIN_CHUNK - 4);
        let mut ends: Vec<u64> = (11..CHAIN_CHUNK).step_by(7).collect();
        ends.extend([CHAIN_CHUNK, CHAIN_CHUNK + 7, CHAIN_CHUNK + 14]);
        for &end in &ends {
            assert!(sys.run_single_quiet::<false, false, true, false, false>(0, Tick(end)));
        }
        let builds: Vec<_> = (0..CHAIN_CHUNK as u32 + 14)
            .filter(|&i| sys.block_cache.lookup(pc + 2 * i).is_some())
            .collect();
        assert_eq!(builds, [CHAIN_CHUNK as u32, CHAIN_CHUNK as u32 + 7]);
        assert_eq!(sys.block_ticks(), 12);
        assert_eq!(sys.chain_probes[0].hops, 2);
        assert_eq!(sys.chain_probes[0].countdown, 1);
    }

    #[test]
    fn block_probe_waits_for_miss_hop_across_windows() {
        let mut sys = Rp2350System::new();
        let pc = 0x2000_0000;
        let head = pc + 0x100;
        sys.bus
            .sram_mut()
            .load(pc, &[1, 0x34].repeat(MAX_BLOCK_INSNS));
        sys.bus.sram_mut().load(head, &0xe7feu16.to_le_bytes());
        let CpuCore::Arm(state) = &mut sys.core0 else {
            unreachable!()
        };
        state.set_pc(pc);
        sys.gpio_dirty = false;
        let due = 13;
        assert!(sys.run_single_quiet::<false, false, true, false, false>(0, Tick(6)));
        assert!(sys.run_single_quiet::<false, false, true, false, false>(0, Tick(12)));
        assert_eq!(sys.block_ticks(), 10);
        assert_eq!(sys.chain_probes[0].countdown, due - 12);
        let CpuCore::Arm(state) = &mut sys.core0 else {
            unreachable!()
        };
        state.set_pc(head);
        assert!(sys.run_single_quiet::<false, false, true, false, false>(0, Tick(due)));
        assert!(sys.block_cache.lookup(head).is_none());
        assert_eq!(sys.chain_probes[0].countdown, 0);
        assert!(sys.run_single_quiet::<false, false, true, false, false>(0, Tick(due + 9)));
        assert_eq!(sys.block_ticks(), 10 + 8);
        assert_eq!(sys.chain_probes[0].slot_retries, SLOT_RETRIES);
        assert_eq!(sys.chain_probes[0].hops, 0);
    }

    #[test]
    fn block_chains_back_to_delay_after_sram_accesses() {
        let mut sys = Rp2350System::new();
        let pc = 0x2000_0000;
        // MOVW r2,#3; SUBS r2,#1; BNE delay; LDR/STR r0,[r1]; B start.
        let code = [0xf240u16, 0x0203, 0x3a01, 0xd1fd, 0x6808, 0x6008, 0xe7f8];
        sys.bus
            .sram_mut()
            .load(pc, &code.map(u16::to_le_bytes).concat());
        let CpuCore::Arm(state) = &mut sys.core0 else {
            unreachable!()
        };
        state.set_pc(pc + 4);
        state.reg.r[1] = pc + 0x100;
        state.reg.r[2] = 3;
        sys.gpio_dirty = false;
        assert!(sys.run_single_quiet::<false, false, true, false, false>(0, Tick(18)));
        assert_eq!(sys.block_ticks(), 17);
    }

    #[test]
    fn block_probe_resets_on_flash_load_and_processor_reset() {
        let mut sys = Rp2350System::new();
        for load in [true, false] {
            sys.chain_probes[0] = ChainProbe {
                countdown: 12,
                stride: CHAIN_MAX_CHUNK,
                hops: 3,
                slot_retries: SLOT_RETRIES,
            };
            if load {
                sys.load_flash_bytes(0x1000_0000, &[0]).unwrap();
            } else {
                sys.apply_reset_domains(1 << 23, 0);
            }
            let probe = sys.chain_probes[0];
            assert_eq!(probe.countdown, 0);
            assert_eq!(probe.stride, CHAIN_CHUNK);
            assert_eq!(probe.hops, 0);
            assert_eq!(probe.slot_retries, 0);
        }
    }

    #[test]
    fn block_window_resumes_from_third_instruction() {
        let mut sys = Rp2350System::new();
        let pc = 0x2000_0000;
        sys.bus
            .sram_mut()
            .load(pc, &[1, 0x34, 1, 0x35, 1, 0x36, 1, 0x37, 0xfa, 0xe7]);
        let CpuCore::Arm(state) = &mut sys.core0 else {
            unreachable!()
        };
        state.set_pc(pc + 4);
        sys.gpio_dirty = false;
        assert!(sys.run_single_quiet::<false, false, true, false, false>(0, Tick(16)));
        assert_eq!(sys.block_ticks(), 15);
        assert!(sys.block_cache.lookup(pc).unwrap().self_loop());
    }

    #[test]
    fn block_decline_retries_the_suffix_after_backoff() {
        let mut sys = Rp2350System::new();
        let pc = 0x2000_0000;
        // Five instructions put both attempts at the LDR after a 35-tick backoff.
        let code = [0x3401u16, 0x6808, 0x3501, 0x3601, 0xe7fa];
        sys.bus
            .sram_mut()
            .load(pc, &code.map(u16::to_le_bytes).concat());
        let CpuCore::Arm(state) = &mut sys.core0 else {
            unreachable!()
        };
        state.set_pc(pc + 2);
        state.r[1] = 0x1000_0000;
        sys.gpio_dirty = false;
        let first = 2 * CHAIN_CHUNK + 1;
        let second = 2 * first + 1;
        for end in [first, first + 8] {
            assert!(sys.run_single_quiet::<false, false, true, false, false>(0, Tick(end)));
            assert_eq!(sys.block_ticks(), 0);
            assert!(sys.block_cache.lookup(pc).unwrap().self_loop());
            assert!(sys.block_cache.lookup(pc + 2).unwrap().runnable());
        }
        assert_eq!(sys.chain_probes[0].countdown, second - 8);

        let CpuCore::Arm(state) = &mut sys.core0 else {
            unreachable!()
        };
        state.r[1] = pc + 0x100;
        assert!(
            sys.run_single_quiet::<false, false, true, false, false>(0, Tick(first + second + 16))
        );
        assert_eq!(sys.block_ticks(), 15);
    }

    #[test]
    fn block_rebuilds_rewritten_negative_entries() {
        for old in [0x4778u16, 0xbf10] {
            let mut sys = Rp2350System::new();
            let pc = 0x2000_0000;
            assert!(!sys.block_cache.fill(pc, &old.to_le_bytes()).runnable());
            sys.bus.sram_mut().load(pc, &0xe7feu16.to_le_bytes());
            let CpuCore::Arm(state) = &mut sys.core0 else {
                unreachable!()
            };
            state.set_pc(pc);
            sys.gpio_dirty = false;
            assert!(sys.run_single_quiet::<false, false, true, false, false>(0, Tick(16)));
            assert_eq!(sys.block_ticks(), 15);
            assert!(sys.block_cache.lookup(pc).unwrap().self_loop());
        }
    }

    #[test]
    fn block_cache_clear_invalidates_all_tags() {
        let mut cache = BlockCache::<Rp2350M33>::default();
        for pc in (0..2048).step_by(2) {
            cache.fill(pc, &0xe7feu16.to_le_bytes());
        }
        cache.clear();
        for pc in (0..2048).step_by(2) {
            assert!(cache.lookup(pc).is_none());
        }
    }

    #[test]
    fn dirty_gpio_prevents_initial_block_attempt() {
        // Normal window selection refuses dirty GPIO. Enter directly to
        // exercise the guard even if that outer restriction changes.
        let mut sys = Rp2350System::new();
        let pc = 0x2000_0000;
        sys.bus.sram_mut().load(pc, &0xe7fd_3401u32.to_le_bytes());
        let CpuCore::Arm(state) = &mut sys.core0 else {
            unreachable!()
        };
        state.set_pc(pc);
        sys.gpio_dirty = true;
        assert!(sys.run_single_quiet::<true, false, true, false, false>(0, Tick(10)));
        assert_eq!(sys.block_ticks(), 0);
        assert!(sys.block_cache.lookup(pc).is_none());
        assert!(!sys.gpio_dirty);
        assert!(sys.block_cache.lookup(pc + 2).is_none());
    }

    #[test]
    fn first_quiet_pio_resolve_primes_high_gpio_bank() {
        let mut sys = Rp2350System::new();
        enable_pads(&mut sys, &[25, 32]);
        sys.bus
            .sram_mut()
            .load(0x2000_0000, &0xe7feu16.to_le_bytes());
        let CpuCore::Arm(state) = &mut sys.core0 else {
            unreachable!()
        };
        state.reg.set_pc(0x2000_0000);
        state.reg.set_sp_main(0x2008_0000);
        sys.periph.io_bank0.write(0x4002_8004 + 25 * 8, 6);
        sys.periph.pio0.instr_mem[0] = 0xe001; // SET PINS, 1 every cycle.
        sys.periph.pio0.sm_config[0].set_base = 25;
        sys.periph.pio0.sm_config[0].set_count = 1;
        sys.periph.pio0.sm_config[0].wrap_top = 0;
        sys.periph.pio0.set_ctrl(1, Tick(0));
        sys.step_one();
        assert_ne!(sys.resolved_gpio.out() & (1 << 25), 0);

        // The low bank is already settled, but the high bank has changed via
        // public host fields since the previous tick.
        sys.periph.io_bank0.write(0x4002_8004 + 32 * 8, 5);
        sys.periph.sio.gpio_hi.set_out_bits(1);
        sys.periph.sio.gpio_hi.set_oe_bits(1);
        sys.resolved_gpio_hi.set_out(0);
        sys.resolved_gpio_hi.set_oe(0);
        // run_until takes a slow final tick at every requested boundary;
        // inspect the quiet loop directly before that tick masks stale hi GPIO.
        assert!(sys.run_single_quiet::<true, false, true, false, false>(0, Tick(100)));
        assert!(sys.fused_ticks() > 50);
        assert_eq!(sys.resolved_gpio_hi.out() & 1, 1);
        assert_eq!(sys.resolved_gpio_hi.oe() & 1, 1);
    }

    #[test]
    fn direct_pio_writes_match_legacy_decode_for_every_alias_offset() {
        fn seeded() -> PioBlock {
            let mut pio = PioBlock::new();
            for (i, word) in pio.instr_mem.iter_mut().enumerate() {
                *word = (0xa55a_u16).rotate_left(i as u32);
            }
            pio.fdebug = 0x0102_0408;
            pio.irq_flags = 0x5a;
            pio.input_sync_bypass = 0x1357_9bdf;
            pio.irq_inte = [0x155, 0x2aa];
            pio.irq_intf = [0x366, 0x099];
            pio
        }
        fn state(pio: &PioBlock) -> String {
            format!(
                "{:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {}",
                pio.instr_mem,
                pio.sm,
                pio.sm_config,
                pio.fifo,
                pio.clkdiv,
                pio.ctrl(),
                pio.fdebug,
                pio.irq_flags,
                pio.input_sync_bypass,
                pio.irq_inte,
                pio.irq_intf,
                pio.gpio_out(),
                pio.gpio_oe(),
                pio.last_gpio_in(),
                pio.sideset_count_hw,
                pio.side_en_hw,
                pio.next_due(),
                pio.has_irq_enabled()
            )
        }
        for (index, base) in [(0, PIO0_BASE), (1, PIO1_BASE), (2, PIO2_BASE)] {
            let mut sys = Rp2350System::new();
            *match index {
                0 => &mut sys.periph.pio0,
                1 => &mut sys.periph.pio1,
                _ => &mut sys.periph.pio2,
            } = seeded();
            let mut old = seeded();
            let mut effects = BusEffects::default();
            let mut bus = SystemBus {
                bus: &mut sys.bus,
                periph: &mut sys.periph,
                dma: &mut sys.dma,
                monitor: &mut sys.global_monitor,
                tick: Tick(0),
                local: CoreBusBinding {
                    arm_privileged: Some(true),
                    nvic: &mut sys.nvic0,
                    scs: &mut sys.scs0,
                    irq_mask: crate::nvic::IrqMask::default(),
                    core_id: 0,
                },
                effects: &mut effects,
            };
            for alias in 0..4u32 {
                for offset in (0..0x1000u32).step_by(4) {
                    let address = base + alias * 0x1000 + offset;
                    let kind = match alias {
                        0 => WriteKind::Normal,
                        1 => WriteKind::Xor,
                        2 => WriteKind::Set,
                        _ => WriteKind::Clr,
                    };
                    let mut value = 0x9248_3615u32.rotate_left((offset / 4) & 31);
                    // §11.7. Exercise alias decoding within valid SM configurations.
                    if (0xc8..0x128).contains(&offset) {
                        match (offset - 0xc8) % 0x18 {
                            0 => value &= 0xffff_0000,
                            8 => value &= !(1 << 16),
                            0x14 => value &= 0x6dff_ffff,
                            _ => {}
                        }
                    }
                    assert!(bus.route_write32(&(), address, value), "{address:#010x}");
                    old.write_reg(offset, value, kind, Tick(0));
                    let actual = match index {
                        0 => &mut bus.periph.pio0,
                        1 => &mut bus.periph.pio1,
                        _ => &mut bus.periph.pio2,
                    };
                    assert_eq!(state(actual), state(&old), "{address:#010x}");
                }
            }
            // RP2350 §2.1.5. Replicate before applying the PIO alias.
            for alias in 0..4u32 {
                let address = base + alias * 0x1000 + 0x038;
                let offset = 0x038;
                let kind = match alias {
                    0 => WriteKind::Normal,
                    1 => WriteKind::Xor,
                    2 => WriteKind::Set,
                    _ => WriteKind::Clr,
                };
                for lane in 0..4u32 {
                    let value = 0x5au8;
                    let next = 0x5a5a_5a5a;
                    bus.write8(&(), address + lane, value).unwrap();
                    old.write_reg(offset, next, kind, Tick(0));
                    let actual = match index {
                        0 => &mut bus.periph.pio0,
                        1 => &mut bus.periph.pio1,
                        _ => &mut bus.periph.pio2,
                    };
                    assert_eq!(state(actual), state(&old), "byte {:#010x}", address + lane);
                }
                for lane in [0u32, 2] {
                    let value = 0xa53cu16;
                    let next = 0xa53c_a53c;
                    bus.write16(&(), address + lane, value).unwrap();
                    old.write_reg(offset, next, kind, Tick(0));
                    let actual = match index {
                        0 => &mut bus.periph.pio0,
                        1 => &mut bus.periph.pio1,
                        _ => &mut bus.periph.pio2,
                    };
                    assert_eq!(
                        state(actual),
                        state(&old),
                        "halfword {:#010x}",
                        address + lane
                    );
                }
            }
        }
    }

    #[test]
    fn direct_pio_reads_match_legacy_decode_for_every_alias_offset() {
        let mut sys = Rp2350System::new();
        for pio in [
            &mut sys.periph.pio0,
            &mut sys.periph.pio1,
            &mut sys.periph.pio2,
        ] {
            pio.fifo[0].tx_push(0x1234_5678);
            pio.fifo[1].rx_push(0x8765_4321);
            pio.fdebug = 0x0102_0408;
            pio.sm[0].delay_remaining = 3;
            pio.sm[0].stall = Some(mimop_rp_common::pio::execute::StallReason::PullEmpty);
        }
        let mut effects = BusEffects::default();
        let mut bus = SystemBus {
            bus: &mut sys.bus,
            periph: &mut sys.periph,
            dma: &mut sys.dma,
            monitor: &mut sys.global_monitor,
            tick: Tick(0),
            local: CoreBusBinding {
                arm_privileged: Some(true),
                nvic: &mut sys.nvic0,
                scs: &mut sys.scs0,
                irq_mask: crate::nvic::IrqMask::default(),
                core_id: 0,
            },
            effects: &mut effects,
        };
        for (index, base) in [(0, PIO0_BASE), (1, PIO1_BASE), (2, PIO2_BASE)] {
            let mut old = PioBlock::new();
            old.fifo[0].tx_push(0x1234_5678);
            old.fifo[1].rx_push(0x8765_4321);
            old.fdebug = 0x0102_0408;
            old.sm[0].delay_remaining = 3;
            old.sm[0].stall = Some(mimop_rp_common::pio::execute::StallReason::PullEmpty);
            for raw in (0..PIO_WINDOW).step_by(4) {
                let address = base + raw;
                let MmioRegion::Pio {
                    index: decoded,
                    offset,
                    ..
                } = decode_mmio(address)
                else {
                    panic!("PIO decode");
                };
                assert_eq!(decoded, index);
                let expected = old.read_reg_mut(offset);
                assert_eq!(
                    bus.route_read32(&(), address),
                    Some(expected),
                    "{address:#010x}"
                );
                for lane in 0..4u32 {
                    let address = address + lane;
                    let expected = (old.read_reg_mut(offset) >> (lane * 8)) as u8;
                    assert_eq!(bus.read8(&(), address), Ok(expected), "{address:#010x}");
                }
                for lane in [0, 2] {
                    let address = address + lane;
                    let expected = (old.read_reg_mut(offset) >> (lane * 8)) as u16;
                    assert_eq!(bus.read16(&(), address), Ok(expected));
                }
            }
        }
    }

    #[test]
    fn pio_poll_value_matches_cpu_reads_for_every_alias_offset() {
        fn seeded() -> PioBlock {
            let mut pio = PioBlock::new();
            pio.fifo[0].tx_push(0x1234_5678);
            pio.fifo[1].rx_push(0x8765_4321);
            pio.fdebug = 0x0102_0408;
            pio
        }

        let mut sys = Rp2350System::new();
        let mut effects = BusEffects::default();
        let mut bus = test_bus(&mut sys, &mut effects);
        for (index, base) in [(0usize, PIO0_BASE), (1, PIO1_BASE), (2, PIO2_BASE)] {
            for alias in [0, 0x1000, 0x2000, 0x3000] {
                for raw in 0..0x200 {
                    for width in [1u32, 2, 4] {
                        let address = base + alias + raw;
                        if !address.is_multiple_of(width) {
                            continue;
                        }
                        let fresh = seeded();
                        match index {
                            0 => bus.periph.pio0 = fresh,
                            1 => bus.periph.pio1 = fresh,
                            _ => bus.periph.pio2 = fresh,
                        }
                        let cpu = match width {
                            1 => bus.read8(&(), address).ok().map(u32::from),
                            2 => bus.read16(&(), address).ok().map(u32::from),
                            _ => bus.read32(&(), address).ok(),
                        };
                        let expected = PioBlock::is_poll_register(raw & !3)
                            .then_some(cpu.expect("poll register is CPU-readable"));
                        assert_eq!(
                            poll_value(bus.periph, address, width),
                            expected,
                            "{address:#010x} width {width}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn prove_poll_lap_accepts_fixed_point_and_rejects_counter() {
        const POLL: [u16; 5] = [0x6853, 0x03DB, 0xD4FC, 0x6111, 0xE7FA];
        const COUNTER: [u16; 5] = [0x6853, 0x03DB, 0xD4FC, 0x3901, 0xE7FA];

        fn proof(code: &[u16], full: bool) -> Option<(PollLap, PollCodeLog)> {
            let mut sys = Rp2350System::new();
            let bytes: Vec<u8> = code.iter().flat_map(|hw| hw.to_le_bytes()).collect();
            sys.bus.sram_mut().load(0x2000_0000, &bytes);
            {
                let CpuCore::Arm(state) = &mut sys.core0 else {
                    unreachable!()
                };
                state.reg.set_pc(0x2000_0000);
                state.reg.r[1] = 0x55;
                state.reg.r[2] = PIO0_BASE;
            }
            if full {
                for value in 1..=4 {
                    sys.periph.pio0.fifo[0].tx_push(value);
                }
                let fstat = sys.periph.pio0.poll_peek(4).unwrap();
                // Execute the read and the flag-setting shift, then return
                // to the shift's PC with the unshifted read value: this is
                // the state at a fast-forward call site after a poll read.
                assert!(sys.step_one());
                assert!(sys.step_one());
                let CpuCore::Arm(state) = &mut sys.core0 else {
                    unreachable!()
                };
                state.reg.set_pc(0x2000_0002);
                state.reg.r[3] = fstat;
            }
            let CpuCore::Arm(state) = &mut sys.core0 else {
                unreachable!()
            };
            let mut effects = BusEffects::default();
            let bus = SystemBus {
                bus: &mut sys.bus,
                periph: &mut sys.periph,
                dma: &mut sys.dma,
                monitor: &mut sys.global_monitor,
                tick: Tick(0),
                local: CoreBusBinding {
                    arm_privileged: Some(true),
                    nvic: &mut sys.nvic0,
                    scs: &mut sys.scs0,
                    irq_mask: crate::nvic::IrqMask::default(),
                    core_id: 0,
                },
                effects: &mut effects,
            };
            prove_poll_lap(
                state,
                &mut sys.decode_cache,
                &*bus.bus,
                bus.periph,
                &sys.mpu0,
                true,
                false,
            )
        }

        let (lap, _) = proof(&POLL, true).expect("fixed-point lap");
        assert_eq!(lap.period, 3);
        assert_eq!(lap.read_offset, 2);
        assert_eq!(lap.addr, PIO0_BASE + 4);
        assert_eq!(lap.width, 4);
        assert_ne!(lap.value & (1 << 16), 0);
        assert!(
            proof(&COUNTER, false).is_none(),
            "counter is not a fixed point"
        );
    }

    #[test]
    fn poll_lap_memo_hit_equals_fresh_proof_and_code_change_misses() {
        const POLL: [u16; 5] = [0x6853, 0x03DB, 0xD4FC, 0x6111, 0xE7FA];
        let mut sys = Rp2350System::new();
        let bytes: Vec<u8> = POLL.iter().flat_map(|hw| hw.to_le_bytes()).collect();
        sys.bus.sram_mut().load(0x2000_0000, &bytes);
        {
            let CpuCore::Arm(state) = &mut sys.core0 else {
                unreachable!()
            };
            state.reg.set_pc(0x2000_0000);
            state.reg.r[1] = 0x55;
            state.reg.r[2] = PIO0_BASE;
        }
        for value in 1..=4 {
            sys.periph.pio0.fifo[0].tx_push(value);
        }
        let fstat = sys.periph.pio0.poll_peek(4).unwrap();
        assert!(sys.step_one());
        assert!(sys.step_one());
        let CpuCore::Arm(state) = &mut sys.core0 else {
            unreachable!()
        };
        state.reg.set_pc(0x2000_0002);
        state.reg.r[3] = fstat;

        let (memo, fresh) = {
            let CpuCore::Arm(state) = &sys.core0 else {
                unreachable!()
            };
            let mut effects = BusEffects::default();
            let bus = SystemBus {
                bus: &mut sys.bus,
                periph: &mut sys.periph,
                dma: &mut sys.dma,
                monitor: &mut sys.global_monitor,
                tick: Tick(0),
                local: CoreBusBinding {
                    arm_privileged: Some(true),
                    nvic: &mut sys.nvic0,
                    scs: &mut sys.scs0,
                    irq_mask: crate::nvic::IrqMask::default(),
                    core_id: 0,
                },
                effects: &mut effects,
            };
            let (lap, code) = prove_poll_lap(
                state,
                &mut sys.decode_cache,
                &*bus.bus,
                bus.periph,
                &sys.mpu0,
                true,
                false,
            )
            .expect("fixed-point lap");
            (
                PollLapMemo {
                    entry: state.clone(),
                    privileged: true,
                    negative: false,
                    mpu: None,
                    code,
                    lap: lap.clone(),
                },
                lap,
            )
        };
        let CpuCore::Arm(state) = &sys.core0 else {
            unreachable!()
        };
        assert!(memo.matches(state, true, false, &sys.mpu0, &sys.bus));
        let hit = memo.lap.clone();
        assert_eq!(hit.period, fresh.period);
        assert_eq!(hit.read_offset, fresh.read_offset);
        assert_eq!(
            (hit.addr, hit.width, hit.value),
            (fresh.addr, fresh.width, fresh.value)
        );
        assert_eq!(hit.pre_read, fresh.pre_read);

        sys.bus.sram_mut().write16(0x2000_0002, 0x039B);
        let CpuCore::Arm(state) = &sys.core0 else {
            unreachable!()
        };
        assert!(!memo.matches(state, true, false, &sys.mpu0, &sys.bus));
        sys.bus.sram_mut().write16(0x2000_0002, 0x03DB);
        let mut changed_mpu = sys.mpu0.clone();
        changed_mpu.write(
            crate::mpu::reg::CTRL,
            crate::mpu::ctrl::ENABLE | crate::mpu::ctrl::PRIVDEFENA,
        );
        assert!(changed_mpu.enabled());
        assert!(!memo.matches(state, true, false, &changed_mpu, &sys.bus));
    }

    #[test]
    fn default_is_arm_arm() {
        let sys = Rp2350System::new();
        assert!(matches!(sys.core0, CpuCore::Arm(_)));
        assert!(matches!(sys.core1, CpuCore::Arm(_)));
    }

    #[test]
    fn riscv_riscv() {
        let sys = Rp2350System::with_arch(ArchSel {
            core0: Arch::RiscV,
            core1: Arch::RiscV,
        });
        assert!(matches!(sys.core0, CpuCore::RiscV(_)));
        assert!(matches!(sys.core1, CpuCore::RiscV(_)));
    }

    #[test]
    fn riscv_selected_system_accepts_sram_fault() {
        let mut sys = Rp2350System::with_arch(ArchSel {
            core0: Arch::RiscV,
            core1: Arch::RiscV,
        });
        sys.inject_sram_xor(0x2000_0100, 0x20).unwrap();
        assert_eq!(sys.bus.sram().read8(0x2000_0100), Some(0x20));
    }

    #[test]
    fn sram_fault_preserves_exclusive_reservation() {
        let mut sys = Rp2350System::new();
        let addr = 0x2000_2010;
        assert!(sys.global_monitor.exclusive_read(0, addr, 4));
        let reservation = sys.global_monitor.reservation(0);
        sys.inject_sram_xor(u64::from(addr), 1).unwrap();
        assert_eq!(sys.global_monitor.reservation(0), reservation);
    }

    #[test]
    fn mixed_arm_riscv() {
        let sys = Rp2350System::with_arch(ArchSel {
            core0: Arch::Arm,
            core1: Arch::RiscV,
        });
        assert!(matches!(sys.core0, CpuCore::Arm(_)));
        assert!(matches!(sys.core1, CpuCore::RiscV(_)));
    }

    #[test]
    fn initial_state() {
        let sys = Rp2350System::new();
        assert_eq!(sys.current_tick(), Tick::ZERO);
        assert!(!sys.is_halted());
        assert!(sys.halt_reason().is_none());
    }

    #[test]
    fn riscv_core0_halts_with_reason() {
        let mut sys = Rp2350System::with_arch(ArchSel {
            core0: Arch::RiscV,
            core1: Arch::Arm,
        });
        assert!(!sys.step_one());
        assert!(sys.halt_reason().unwrap().contains("RISC-V"));
    }

    #[test]
    fn funcsel_gates_resolved_gpio() {
        let mut sys = Rp2350System::new();
        enable_pads(&mut sys, &[25]);
        // Drive GPIO25 from SIO without selecting FUNCSEL=SIO.
        sys.periph.sio.write(0, 0x038, 1 << 25); // OE_SET
        sys.periph.sio.write(0, 0x018, 1 << 25); // OUT_SET
        sys.resolve_gpio();
        assert!(!sys.resolved_gpio.is_output_high(25), "gated by FUNCSEL");
        // Select SIO for GPIO25 and re-resolve.
        sys.periph.io_bank0.write(IO_BANK0_BASE + 0x004 + 25 * 8, 5);
        sys.resolve_gpio();
        assert!(sys.resolved_gpio.is_output_high(25));
    }

    #[test]
    fn decode_scs_region_covers_cpacr() {
        // CPACR lives at 0xE000ED88; the 4KB SCS window 0xE000E000-EFFF
        // must classify it (and any sibling SCB/NVIC/SysTick register)
        // as `Scs`.
        assert_eq!(decode_mmio(0xE000_ED88), MmioRegion::Scs { offset: 0xD88 });
        assert_eq!(decode_mmio(0xE000_E000), MmioRegion::Scs { offset: 0 });
        assert_eq!(decode_mmio(0xE000_EFFC), MmioRegion::Scs { offset: 0xFFC });
        // Beyond the SCS window we fall back to the generic PPB bucket
        // (e.g. ITM at 0xE000_0000).
        assert_eq!(decode_mmio(0xE000_0000), MmioRegion::Ppb);
        assert_eq!(decode_mmio(0xE000_F000), MmioRegion::Ppb);
    }

    #[test]
    fn cpacr_read_write_round_trip_via_system_bus() {
        let mut sys = Rp2350System::new();
        let mut effects = BusEffects::default();
        let mut sys_bus = SystemBus {
            bus: &mut sys.bus,
            periph: &mut sys.periph,
            dma: &mut sys.dma,
            monitor: &mut sys.global_monitor,
            tick: sys.current_tick,
            local: CoreBusBinding {
                arm_privileged: Some(true),
                nvic: &mut sys.nvic0,
                scs: &mut sys.scs0,
                irq_mask: crate::nvic::IrqMask::default(),
                core_id: 0,
            },
            effects: &mut effects,
        };
        // Reads must return 0 at reset (FPU disabled) and never raise
        // BusError::Unmapped.
        assert_eq!(sys_bus.read32(&(), 0xE000_ED88).unwrap(), 0);
        // Writes must be accepted (firmware enables FPU via CPACR[23:20] =
        // 0xF). CPACR retains the CP10/CP11 access-control bits.
        sys_bus
            .write32(&(), 0xE000_ED88, 0x00F0_0000)
            .expect("CPACR write must succeed");
        // Read-after-write returns the retained CP10/CP11 enable bits.
        assert_eq!(sys_bus.read32(&(), 0xE000_ED88).unwrap(), 0x00F0_0000);
    }

    #[test]
    fn hi_bank_funcsel_gates_resolved_gpio() {
        // Drive GPIO40 (hi-bank bit 8) from SIO without FUNCSEL=SIO.
        let mut sys = Rp2350System::new();
        enable_pads(&mut sys, &[40]);
        sys.periph.sio.write(0, 0x03C, 1 << 8); // GPIO_HI_OE_SET, hi bit8 == GPIO40
        sys.periph.sio.write(0, 0x01C, 1 << 8); // GPIO_HI_OUT_SET, hi bit8 == GPIO40
        sys.resolve_gpio();
        assert!(
            !sys.resolved_gpio_hi.is_output_high(8),
            "hi bank gated by FUNCSEL"
        );

        // Select FUNCSEL=SIO for GPIO40 via IO_BANK0 (pin 40, CTRL @ +0x004 + 40*8).
        sys.periph
            .io_bank0
            .write(IO_BANK0_BASE + 0x004 + 40 * 8, FUNCSEL_SIO as u32);
        sys.resolve_gpio();
        assert!(
            sys.resolved_gpio_hi.is_output_high(8),
            "hi bank drives pad once FUNCSEL=SIO"
        );
        // Lo bank must be untouched by hi-bank traffic.
        assert_eq!(sys.resolved_gpio.out(), 0);
        assert_eq!(sys.resolved_gpio.oe(), 0);
    }

    #[test]
    fn lo_and_hi_banks_are_independent() {
        let mut sys = Rp2350System::new();
        enable_pads(&mut sys, &[25, 32]);
        // Configure GPIO25 (lo bank) and GPIO32 (hi bank, hi bit0).
        sys.periph
            .io_bank0
            .write(IO_BANK0_BASE + 0x004 + 25 * 8, FUNCSEL_SIO as u32);
        sys.periph
            .io_bank0
            .write(IO_BANK0_BASE + 0x004 + 32 * 8, FUNCSEL_SIO as u32);
        sys.periph.sio.write(0, 0x038, 1 << 25); // lo OE_SET
        sys.periph.sio.write(0, 0x018, 1 << 25); // lo OUT_SET
        sys.periph.sio.write(0, 0x03C, 1 << 0); // hi OE_SET, bit 0 == GPIO32
        sys.periph.sio.write(0, 0x01C, 1 << 0); // hi OUT_SET, bit 0 == GPIO32
        sys.resolve_gpio();
        assert!(sys.resolved_gpio.is_output_high(25));
        assert!(sys.resolved_gpio_hi.is_output_high(0));
        // Stale bits do not leak across banks.
        assert_eq!(sys.resolved_gpio.out() & !(1 << 25), 0);
        assert_eq!(sys.resolved_gpio_hi.out() & !1, 0);

        // Clearing the lo bank only must not disturb hi.
        sys.periph.sio.write(0, 0x020, 1 << 25); // lo OUT_CLR
        sys.resolve_gpio();
        assert!(!sys.resolved_gpio.is_output_high(25));
        assert!(
            sys.resolved_gpio_hi.is_output_high(0),
            "hi bank unaffected by lo write"
        );
    }

    #[test]
    fn hi_bank_oe_reflected_in_resolved_state() {
        let mut sys = Rp2350System::new();
        enable_pads(&mut sys, &[47]);
        sys.periph
            .io_bank0
            .write(IO_BANK0_BASE + 0x004 + 47 * 8, FUNCSEL_SIO as u32);
        // GPIO47 == hi bit 15.
        sys.periph.sio.write(0, 0x034, 1 << 15); // GPIO_HI_OE
        sys.periph.sio.write(0, 0x014, 1 << 15); // GPIO_HI_OUT
        sys.resolve_gpio();
        assert!(sys.resolved_gpio_hi.pin_oe(15));
        assert!(sys.resolved_gpio_hi.pin_out(15));
        assert!(sys.resolved_gpio_hi.is_output_high(15));
    }

    #[test]
    fn decode_sio_and_uart_regions() {
        assert_eq!(decode_mmio(0xD000_0018), MmioRegion::Sio { offset: 0x018 });
        assert!(matches!(
            decode_mmio(0x4007_0000),
            MmioRegion::Uart {
                index: 0,
                offset: 0,
                ..
            }
        ));
        assert!(matches!(
            decode_mmio(0x4007_8000),
            MmioRegion::Uart { index: 1, .. }
        ));
        // APB SET alias (+0x2000) on UART0 UARTCR.
        assert!(matches!(
            decode_mmio(0x4007_2030),
            MmioRegion::Uart {
                index: 0,
                offset: 0x030,
                write_kind: WriteKind::Set,
            }
        ));
        // IO_BANK0 lands in Other with alias stripped.
        assert!(matches!(
            decode_mmio(0x4002_80CC),
            MmioRegion::Other {
                addr: 0x4002_80CC,
                write_kind: WriteKind::Normal,
            }
        ));
    }

    #[test]
    fn window_local_read_classification() {
        let mut sys = Rp2350System::new();
        let local = |addr| sys.periph.window_local_read(&decode_mmio(addr), Tick(0));
        for alias in [0, 0x1000, 0x2000, 0x3000] {
            for base in [UART0_BASE, UART1_BASE] {
                for offset in 0..4 {
                    assert!(!local(base + alias + offset));
                }
                for offset in [4, 0x18, 0x19, 0x40, 0xffc] {
                    assert!(local(base + alias + offset));
                }
            }
            for base in [TIMER0_BASE, TIMER1_BASE] {
                for offset in 0..=0x48 {
                    assert_eq!(
                        local(base + alias + offset),
                        matches!(offset, 8 | 12 | 0x24 | 0x28)
                    );
                }
            }
        }
        for offset in [0, 4, 0x50, 0x51, 0x52, 0x54, 0x58, 0x100] {
            assert_eq!(local(SIO_BASE + offset), matches!(offset, 4 | 0x50));
        }
        assert!(!local(0xe000_e010));

        sysbus_write32(&mut sys, 0x4004_800c, 1);
        sysbus_write32(&mut sys, 0x4004_8000, 0x00fa_baa0);
        let fr = decode_mmio(UART1_BASE + 0x18);
        assert!(sys.periph.window_local_read(&fr, Tick(3199)));
        assert!(!sys.periph.window_local_read(&fr, Tick(3200)));
        assert!(!sys.periph.window_local_read(&fr, Tick(3201)));
    }

    #[test]
    fn decode_timer_regions() {
        // TIMER0 base.
        assert!(matches!(
            decode_mmio(0x400b_0028),
            MmioRegion::Timer {
                index: 0,
                offset: 0x028,
                write_kind: WriteKind::Normal,
            }
        ));
        // TIMER1 base.
        assert!(matches!(
            decode_mmio(0x400b_8028),
            MmioRegion::Timer {
                index: 1,
                offset: 0x028,
                ..
            }
        ));
        // APB SET alias (+0x2000) on TIMER0 INTE.
        assert!(matches!(
            decode_mmio(0x400b_2038),
            MmioRegion::Timer {
                index: 0,
                offset: 0x038,
                write_kind: WriteKind::Set,
            }
        ));
    }

    #[test]
    fn system_bus_routes_timer0_reads_and_writes() {
        let mut sys = Rp2350System::new();
        let mut effects = BusEffects::default();
        let mut sb = SystemBus {
            bus: &mut sys.bus,
            periph: &mut sys.periph,
            dma: &mut sys.dma,
            monitor: &mut sys.global_monitor,
            tick: Tick(0),
            local: CoreBusBinding {
                arm_privileged: Some(true),
                nvic: &mut sys.nvic0,
                scs: &mut sys.scs0,
                irq_mask: crate::nvic::IrqMask::default(),
                core_id: 0,
            },
            effects: &mut effects,
        };
        // Write ALARM0 at TIMER0 base + 0x10, then read it back through INTE/ARMED.
        sb.write32(&(), 0x400b_0010, 1234).unwrap();
        let armed = sb.read32(&(), 0x400b_0020).unwrap();
        assert_eq!(armed & 0x0F, 0x01, "TIMER0 ALARM0 should be armed");
        // Independent: TIMER1 ARMED must still be 0.
        let armed1 = sb.read32(&(), 0x400b_8020).unwrap();
        assert_eq!(armed1 & 0x0F, 0x00);
    }

    /// the DMA controller is wired into the
    /// RP2350 system at MMIO 0x5000_0000-0x5000_0FFF. The N_CHANNELS
    /// global register — at offset **0x468** on RP2350 (vs 0x448 on the
    /// RP2040, where 0x448 is TIMER2) — should report 16, confirming both
    /// that the mount is live and that the const-generic
    /// `DmaControllerN<16>` materialises the 16-channel hardware shape.
    #[test]
    fn dma_n_channels_reports_16_via_system_bus() {
        let mut sys = Rp2350System::new();
        let mut effects = BusEffects::default();
        let mut sb = SystemBus {
            bus: &mut sys.bus,
            periph: &mut sys.periph,
            dma: &mut sys.dma,
            monitor: &mut sys.global_monitor,
            tick: Tick(0),
            local: CoreBusBinding {
                arm_privileged: Some(true),
                nvic: &mut sys.nvic0,
                scs: &mut sys.scs0,
                irq_mask: crate::nvic::IrqMask::default(),
                core_id: 0,
            },
            effects: &mut effects,
        };
        // DMA base = 0x5000_0000, RP2350 N_CHANNELS offset = 0x468.
        let n = sb.read32(&(), 0x5000_0468).unwrap();
        assert_eq!(n, 16, "RP2350 DMA must report 16 channels");
        // 0x448 is TIMER2 on RP2350 (unimplemented) — must NOT be N_CHANNELS.
        let timer2 = sb.read32(&(), 0x5000_0448).unwrap();
        assert_eq!(timer2, 0, "0x448 is not N_CHANNELS on RP2350");
    }

    /// confirm the four RP2350-only DMA channels
    /// (12, 13, 14, 15 — present in `DmaControllerN<16>` but not in
    /// the RP2040's 12-channel build) are fully addressable through the
    /// SystemBus MMIO routing. Round-trips a unique value through each
    /// of ch11 (last RP2040 channel, sanity) and ch12..15 (RP2350-only)
    /// at the per-channel READ_ADDR offset, then reads back and asserts
    /// each channel kept its own value — proving the const-generic
    /// `[DmaChannel; 16]` storage and the channel-stride decode both
    /// reach the upper four slots correctly.
    #[test]
    fn dma_rp2350_only_channels_12_to_15_round_trip_via_system_bus() {
        let mut sys = Rp2350System::new();
        let mut effects = BusEffects::default();
        let mut sb = SystemBus {
            bus: &mut sys.bus,
            periph: &mut sys.periph,
            dma: &mut sys.dma,
            monitor: &mut sys.global_monitor,
            tick: Tick(0),
            local: CoreBusBinding {
                arm_privileged: Some(true),
                nvic: &mut sys.nvic0,
                scs: &mut sys.scs0,
                irq_mask: crate::nvic::IrqMask::default(),
                core_id: 0,
            },
            effects: &mut effects,
        };

        // DMA base = 0x5000_0000, channel stride = 0x40, READ_ADDR offset = 0x00.
        // Distinct value per channel so a stride-decode bug that
        // collapsed channels to the same slot would surface.
        let dma_base: u32 = 0x5000_0000;
        let stride: u32 = 0x40;
        let cases: &[(u32, u32)] = &[
            (11, 0xC0DE_1111), // last RP2040 channel — sanity
            (12, 0xC0DE_1212),
            (13, 0xC0DE_1313),
            (14, 0xC0DE_1414),
            (15, 0xC0DE_1515),
        ];

        for &(ch, value) in cases {
            let read_addr = dma_base + ch * stride;
            sb.write32(&(), read_addr, value).unwrap();
        }
        for &(ch, value) in cases {
            let read_addr = dma_base + ch * stride;
            let got = sb.read32(&(), read_addr).unwrap();
            assert_eq!(
                got, value,
                "DMA ch{ch} READ_ADDR round-trip: got {got:#010X}, want {value:#010X}"
            );
        }
    }

    /// the RP2350-only IRQ 2/3 enable + force
    /// registers (INTE2/INTF2 @ 0x424/0x428, INTE3/INTF3 @ 0x434/0x438)
    /// must round-trip independently. INTS2 / INTS3 should equal
    /// `(INTR | INTF) & INTE` per IRQ. Wiring to the NVIC is future
    /// work; this test only proves the register layer is live.
    #[test]
    fn dma_rp2350_irq2_and_irq3_register_round_trip() {
        let mut sys = Rp2350System::new();
        let mut effects = BusEffects::default();
        let mut sb = SystemBus {
            bus: &mut sys.bus,
            periph: &mut sys.periph,
            dma: &mut sys.dma,
            monitor: &mut sys.global_monitor,
            tick: Tick(0),
            local: CoreBusBinding {
                arm_privileged: Some(true),
                nvic: &mut sys.nvic0,
                scs: &mut sys.scs0,
                irq_mask: crate::nvic::IrqMask::default(),
                core_id: 0,
            },
            effects: &mut effects,
        };

        // Enable ch12/ch13 on IRQ_2; ch14/ch15 on IRQ_3.
        sb.write32(&(), 0x5000_0424, 0x3000).unwrap(); // INTE2: bits 12,13
        sb.write32(&(), 0x5000_0434, 0xC000).unwrap(); // INTE3: bits 14,15
        // Force ch12 on IRQ_2 (INTF2 bit 12) and ch14 on IRQ_3 (INTF3 bit 14).
        sb.write32(&(), 0x5000_0428, 0x1000).unwrap(); // INTF2
        sb.write32(&(), 0x5000_0438, 0x4000).unwrap(); // INTF3

        // Read back: enables and forces must reflect the writes.
        assert_eq!(sb.read32(&(), 0x5000_0424).unwrap(), 0x3000, "INTE2");
        assert_eq!(sb.read32(&(), 0x5000_0428).unwrap(), 0x1000, "INTF2");
        assert_eq!(sb.read32(&(), 0x5000_0434).unwrap(), 0xC000, "INTE3");
        assert_eq!(sb.read32(&(), 0x5000_0438).unwrap(), 0x4000, "INTF3");

        // INTS2 = (INTR | INTF2) & INTE2. INTR is 0 (no real completion
        // has happened); INTF2 forces bit 12 inside the INTE2 mask, so
        // INTS2 = 0x1000. INTS3 = (0 | 0x4000) & 0xC000 = 0x4000.
        assert_eq!(sb.read32(&(), 0x5000_042C).unwrap(), 0x1000, "INTS2");
        assert_eq!(sb.read32(&(), 0x5000_043C).unwrap(), 0x4000, "INTS3");
    }

    /// `settle_dma_irqs` wires the four DMA IRQ lines
    /// to per-core NVIC IRQs 10/11/12/13. Force each line independently
    /// (INTE | INTF on a distinct channel bit) and confirm the matching
    /// NVIC IRQ — and only that one — goes pending after the settle pass.
    #[test]
    fn dma_irq_0_to_3_each_pend_their_nvic_line() {
        // (INTE offset, INTF offset, channel bit, expected NVIC IRQ).
        let cases: &[(u32, u32, u32, u8)] = &[
            (0x404, 0x408, 1 << 0, 10),  // DMA_IRQ_0
            (0x414, 0x418, 1 << 3, 11),  // DMA_IRQ_1
            (0x424, 0x428, 1 << 12, 12), // DMA_IRQ_2 (RP2350-only)
            (0x434, 0x438, 1 << 14, 13), // DMA_IRQ_3 (RP2350-only)
        ];
        for &(inte, intf, bit, irq) in cases {
            let mut sys = Rp2350System::new();
            // INTE arms the line; INTF forces the channel bit so INTS != 0
            // without needing a real transfer to latch INTR.
            sys.dma.write_reg(inte, bit, WriteKind::Normal);
            sys.dma.write_reg(intf, bit, WriteKind::Normal);

            sys.settle_dma_irqs();

            assert!(
                sys.nvic0.is_pending(irq),
                "DMA line for NVIC IRQ {irq} must be pending after settle"
            );
            // No other DMA line should have been raised.
            for &(_, _, _, other) in cases {
                if other != irq {
                    assert!(
                        !sys.nvic0.is_pending(other),
                        "IRQ {other} must stay clear when only IRQ {irq} fired"
                    );
                }
            }
        }
    }

    /// A line that is forced (INTF) but **not enabled** (INTE = 0) yields
    /// INTS = (INTR | INTF) & INTE = 0, so it must not pend the NVIC.
    /// Likewise a fully idle controller (`has_irq_enabled` false) is a
    /// no-op — the short-circuit guard keeps the hot path cheap.
    #[test]
    fn dma_irq_unenabled_line_does_not_pend() {
        // INTF set, INTE clear → masked status is zero.
        let mut sys = Rp2350System::new();
        sys.dma.write_reg(0x408, 1 << 0, WriteKind::Normal); // INTF0 only
        sys.settle_dma_irqs();
        assert!(
            !sys.nvic0.is_pending(10),
            "INTE=0 line must not reach the NVIC even with INTF set"
        );

        // Completely idle controller: nothing armed anywhere.
        let mut idle = Rp2350System::new();
        assert!(!idle.dma.has_irq_enabled());
        idle.settle_dma_irqs();
        for irq in 10..=13u8 {
            assert!(
                !idle.nvic0.is_pending(irq),
                "idle DMA must not pend IRQ {irq}"
            );
        }
    }

    /// `is_active` guard (edge-vs-level): while a DMA handler is in flight
    /// (the NVIC IABR active bit is set) the settle pass must not re-assert
    /// the pending bit for that same line.
    #[test]
    fn dma_irq_active_line_is_not_re_set() {
        let mut sys = Rp2350System::new();
        sys.dma.write_reg(0x404, 1 << 0, WriteKind::Normal); // INTE0
        sys.dma.write_reg(0x408, 1 << 0, WriteKind::Normal); // INTF0 → INTS0 != 0

        // Simulate "handler running": IRQ10 is active, pending already taken.
        sys.nvic0.set_active(10);
        assert!(!sys.nvic0.is_pending(10));

        sys.settle_dma_irqs();

        assert!(
            !sys.nvic0.is_pending(10),
            "active line must not be re-pended while its handler runs"
        );
    }

    /// Dual-core: when core1 is running, a shared DMA line pends on *both*
    /// per-core NVICs (delivery is then gated by each core's own enable).
    /// Before core1 launches, only core0's NVIC is touched.
    #[test]
    fn dma_irq_pends_both_cores_when_core1_running() {
        // Single-core: core1 NVIC must stay untouched.
        let mut sys = Rp2350System::new();
        sys.dma.write_reg(0x404, 1 << 0, WriteKind::Normal); // INTE0
        sys.dma.write_reg(0x408, 1 << 0, WriteKind::Normal); // INTF0
        sys.settle_dma_irqs();
        assert!(sys.nvic0.is_pending(10), "core0 must pend");
        assert!(
            !sys.nvic1.is_pending(10),
            "core1 NVIC must not be touched while dormant"
        );

        // Dual-core: launch core1, then the same line pends on both NVICs.
        let mut dual = Rp2350System::new();
        dual.launch_core1(0x2000_0000, 0x2008_0000, 0x2000_2000);
        assert!(dual.core1_running);
        dual.dma.write_reg(0x404, 1 << 0, WriteKind::Normal);
        dual.dma.write_reg(0x408, 1 << 0, WriteKind::Normal);
        dual.settle_dma_irqs();
        assert!(dual.nvic0.is_pending(10), "core0 must pend (dual)");
        assert!(dual.nvic1.is_pending(10), "core1 must pend when running");
    }

    /// End-to-end through `step_one`: arm a DMA line, run one system step,
    /// and confirm the post-step settle pass raised the NVIC pending bit.
    /// Proves the wiring is reachable from the real execution loop, not
    /// just by calling `settle_dma_irqs` directly.
    #[test]
    fn dma_irq_pends_via_step_one() {
        let mut sys = Rp2350System::new();
        // `B .` self-loop keeps PC stable; we only care about the settle pass.
        install_b_dot_loop_and_handler(&mut sys);
        // Arm DMA_IRQ_0 (NVIC IRQ 10) via INTE0 | INTF0 on channel 0.
        sys.dma.write_reg(0x404, 1 << 0, WriteKind::Normal);
        sys.dma.write_reg(0x408, 1 << 0, WriteKind::Normal);

        assert!(!sys.nvic0.is_pending(10), "precondition: not yet pending");
        assert!(sys.step_one(), "step halted: {:?}", sys.halt_reason());
        assert!(
            sys.nvic0.is_pending(10),
            "step_one must run settle_dma_irqs and pend NVIC IRQ 10"
        );
    }

    // -- autonomous memory-to-memory DMA engine -------

    const DMA_BASE: u32 = 0x5000_0000;
    const CH_READ_ADDR: u32 = 0x00;
    const CH_WRITE_ADDR: u32 = 0x04;
    const CH_TRANS_COUNT: u32 = 0x08;
    const CH_CTRL_TRIG: u32 = 0x0C;

    const CTRL_EN: u32 = 1 << 0;
    const CTRL_DATA_SIZE_BYTE: u32 = 0 << 2;
    const CTRL_DATA_SIZE_HALF: u32 = 1 << 2;
    const CTRL_DATA_SIZE_WORD: u32 = 2 << 2;
    const CTRL_INCR_READ: u32 = 1 << 4;
    const CTRL_INCR_WRITE: u32 = 1 << 6;
    const CTRL_TREQ_UNPACED: u32 = 0x3F << 17;
    const CTRL_IRQ_QUIET: u32 = 1 << 23;

    /// Drop a `B .` self-loop at 0x2000_0000 and park core0 there so the
    /// step loop makes no forward bus traffic of its own — DMA is the only
    /// active bus master. (Lighter than `install_b_dot_loop_and_handler`,
    /// which also wires a TIMER0 handler/VTOR we don't want here.)
    fn install_idle_b_dot_loop(sys: &mut Rp2350System) {
        sys.bus.sram_mut().load(0x2000_0000, &[0xFE, 0xE7]); // B .
        let CpuCore::Arm(state) = &mut sys.core0 else {
            unreachable!();
        };
        state.reg.set_pc(0x2000_0000);
        state.reg.set_sp_main(0x2008_0000);
        state.reg.set_lr(0xDEAD_BEEF);
    }

    // RP2350 §§3.1.1, 3.1.4–6, Table 78.
    #[test]
    fn mirrored_sio() {
        use mimop::state::SaveState;
        let mut sys = Rp2350System::new();
        install_idle_b_dot_loop(&mut sys);
        let ns = 0xd002_0000;
        let s = 0xd000_0000;
        assert_eq!(sysbus_read32(&mut sys, ns + 0x100), 1);
        assert_eq!(sysbus_read32(&mut sys, s + 0x100), 1);
        sysbus_write32(&mut sys, ns + 0x100, 0);
        assert_eq!(sysbus_read32(&mut sys, s + 0x5c), 1);
        sysbus_write32(&mut sys, s + 0x190, 1);
        assert!(
            test_bus(&mut sys, &mut BusEffects::default())
                .read32(&(), s + 0x80)
                .is_err()
        );
        sysbus_write32(&mut sys, ns + 0x80, 42);
        assert_eq!(sysbus_read32(&mut sys, ns + 0x80), 42);
        for (owner, other, secure) in [(s, ns, 0), (ns, s, 1 << 5)] {
            sysbus_write32(&mut sys, s + 0x190, secure | 1);
            sysbus_write32(&mut sys, owner + 0x1c0, 1 << 28);
            sysbus_write32(&mut sys, owner + 0x1c4, 0);
            assert_eq!(sysbus_read32(&mut sys, owner + 0x1cc), 0x1004_0100);
            assert_eq!(sysbus_read32(&mut sys, owner + 0x1cc), 0x3fff_ffff);
            assert!(
                test_bus(&mut sys, &mut BusEffects::default())
                    .read32(&(), other + 0x1cc)
                    .is_err()
            );
        }
        sysbus_write32(&mut sys, s + 0x10, 0x55);
        sysbus_write32(&mut sys, ns + 0x10, 0);
        assert_eq!(sysbus_read32(&mut sys, s + 0x10), 0x55);
        sysbus_write32(&mut sys, ns + 0x188, 1);
        let saved = sys.save_state().unwrap();
        sys.restore_state(&saved).unwrap();
        sys.run_until(Tick(8));
        assert!(sys.nvic0.is_pending(28));
        assert!(!sys.nvic0.is_pending(26));
    }

    // RP2350 §§12.15.3 and 4.4.6. TX reads follow the APB view without popping RX.
    #[test]
    fn platform_and_aux_tx() {
        let mut sys = Rp2350System::new();
        sysbus_write32(&mut sys, 0x4016_0000, 0);
        assert_eq!(sysbus_read32(&mut sys, 0x4016_0000), 1);
        assert_eq!(sysbus_read32(&mut sys, 0x5050_0004), 0);
    }

    // RP2350 §3.7.5 Tables 149–150. Both enables gate CYCCNT.
    #[test]
    fn firmware_cycle_counter() {
        use mimop::state::SaveState;
        const CTRL: u32 = 0xe0001000;
        const CNT: u32 = CTRL + 4;
        let mut sys = Rp2350System::new();
        install_idle_b_dot_loop(&mut sys);
        sysbus_write32(&mut sys, CTRL, 1);
        sysbus_write32(&mut sys, CNT, u32::MAX);
        sys.run_until(Tick(7));
        assert_eq!(sysbus_read32(&mut sys, CNT), u32::MAX);
        sysbus_write32(&mut sys, 0xe000_edfc, 1 << 24);
        let mut seed = 11u32;
        for _ in 0..16 {
            let saved = sys.save_state().unwrap();
            let mut other = Rp2350System::new();
            other.restore_state(&saved).unwrap();
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let end = Tick(sys.current_tick.0 + 1 + u64::from(seed % 71));
            sys.run_until(end);
            while other.current_tick < end {
                other.step_one();
            }
            for m in [&mut sys, &mut other] {
                assert_eq!(sysbus_read32(m, CNT), end.0 as u32 - 8);
            }
        }
        sysbus_write32(&mut sys, CTRL, 0x800001);
        let stopped = sysbus_read32(&mut sys, CNT);
        sys.step_one();
        assert_eq!(sysbus_read32(&mut sys, CNT), stopped);
    }

    // RP2350 §§3.5.7, 3.7.4.11–12. Firmware PPB programming must be visible in the report.
    #[test]
    fn firmware_trace_warning() {
        let mut sys = Rp2350System::new();
        sysbus_write32(&mut sys, 0xe0000e80, 3);
        assert!(sys.leniencies().contains(&Leniency::FirmwareTrace));
    }

    /// Write a 32-bit word through the real `SystemBus` MMIO decode path
    /// (the same route a firmware `STR` to the DMA window takes), so these
    /// tests exercise step-5's MMIO wiring end-to-end rather than poking the
    /// controller directly.
    fn sysbus_write32(sys: &mut Rp2350System, addr: u32, value: u32) {
        let mut effects = BusEffects::default();
        let mut sb = SystemBus {
            bus: &mut sys.bus,
            periph: &mut sys.periph,
            dma: &mut sys.dma,
            monitor: &mut sys.global_monitor,
            tick: sys.current_tick,
            local: CoreBusBinding {
                arm_privileged: Some(true),
                nvic: &mut sys.nvic0,
                scs: &mut sys.scs0,
                irq_mask: crate::nvic::IrqMask::default(),
                core_id: 0,
            },
            effects: &mut effects,
        };
        sb.write32(&(), addr, value).expect("DMA MMIO write32");
    }

    /// Program channel 0 for a memory-to-memory transfer via SystemBus MMIO.
    fn program_ch0_m2m(
        sys: &mut Rp2350System,
        read_addr: u32,
        write_addr: u32,
        count: u32,
        ctrl: u32,
    ) {
        sysbus_write32(sys, DMA_BASE + CH_READ_ADDR, read_addr);
        sysbus_write32(sys, DMA_BASE + CH_WRITE_ADDR, write_addr);
        sysbus_write32(sys, DMA_BASE + CH_TRANS_COUNT, count);
        sysbus_write32(sys, DMA_BASE + CH_CTRL_TRIG, ctrl);
    }

    /// (a) Single-channel memory-to-memory word copy driven by `step_one`.
    /// The engine must autonomously move every word from src to dst and, on
    /// the final unit, latch `INTR` bit 0 (read back through MMIO at 0x400).
    #[test]
    fn dma_m2m_word_copy_via_step_one_latches_intr() {
        let mut sys = Rp2350System::new();
        install_idle_b_dot_loop(&mut sys);

        let src = [0x1111_1111u32, 0x2222_2222, 0x3333_3333, 0x4444_4444];
        let src_addr = 0x2000_3000u32;
        let dst_addr = 0x2000_4000u32;
        for (i, w) in src.iter().enumerate() {
            sys.bus
                .sram_mut()
                .load(src_addr + (i as u32) * 4, &w.to_le_bytes());
        }

        program_ch0_m2m(
            &mut sys,
            src_addr,
            dst_addr,
            src.len() as u32,
            CTRL_EN | CTRL_DATA_SIZE_WORD | CTRL_INCR_READ | CTRL_INCR_WRITE | CTRL_TREQ_UNPACED,
        );
        assert!(
            sys.dma.has_active_channels(),
            "CTRL_TRIG with EN+count must activate the channel"
        );
        // Nothing moved yet, no INTR.
        assert_eq!(sys.dma.read_reg(0x400) & 1, 0, "INTR not yet latched");

        // One unit per step; give a couple of idle steps of slack.
        for _ in 0..(src.len() + 2) {
            assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
        }

        for (i, w) in src.iter().enumerate() {
            let got = sys.bus.read32(&(), dst_addr + (i as u32) * 4).unwrap();
            assert_eq!(got, *w, "dst word {i} mismatch");
        }
        assert!(
            !sys.dma.has_active_channels(),
            "channel must go idle once TRANS_COUNT units complete"
        );
        assert_eq!(
            sys.dma.read_reg(0x400) & 1,
            1,
            "completion must latch INTR bit 0"
        );
    }

    /// (b) End-to-end: a real DMA transfer's `INTR` latch must propagate
    /// through `settle_dma_irqs` to the NVIC and dispatch the DMA_IRQ_0
    /// (NVIC IRQ 10) exception handler. Without forcing INTF, the interrupt is
    /// raised by an actual memory-to-memory transfer completing.
    #[test]
    fn dma_m2m_completion_dispatches_irq10_handler() {
        let mut sys = Rp2350System::new();
        install_idle_b_dot_loop(&mut sys);

        // Minimal handler at 0x2000_1000: `BX LR`. We only need to observe
        // exception entry (mode → Handler), never the return.
        sys.bus
            .sram_mut()
            .load(0x2000_1000, &0x4770u16.to_le_bytes());
        // Vector table at 0x2000_2000. DMA_IRQ_0 = NVIC IRQ 10 = exception
        // number 16 + 10 = 26, vector offset 26 * 4 = 0x68.
        let handler_addr: u32 = 0x2000_1001; // Thumb bit set
        sys.bus
            .sram_mut()
            .load(0x2000_2068, &handler_addr.to_le_bytes());
        sys.scs0.write(0xD08, 0x2000_2000); // VTOR
        sys.nvic0.write_reg(0x100, 1 << 10); // ISER0: enable IRQ 10

        // Arm DMA_IRQ_0: INTE0 bit 0 (so the latched INTR reaches INTS0).
        sysbus_write32(&mut sys, DMA_BASE + 0x404, 1);

        // Program a tiny m2m transfer (2 words).
        let src_addr = 0x2000_3000u32;
        let dst_addr = 0x2000_4000u32;
        sys.bus
            .sram_mut()
            .load(src_addr, &0xCAFE_F00Du32.to_le_bytes());
        sys.bus
            .sram_mut()
            .load(src_addr + 4, &0x1234_5678u32.to_le_bytes());
        program_ch0_m2m(
            &mut sys,
            src_addr,
            dst_addr,
            2,
            CTRL_EN | CTRL_DATA_SIZE_WORD | CTRL_INCR_READ | CTRL_INCR_WRITE | CTRL_TREQ_UNPACED,
        );

        let mut entered = false;
        for _ in 0..16 {
            assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
            let CpuCore::Arm(s) = &sys.core0 else {
                unreachable!()
            };
            if s.mode() == ExecMode::Handler {
                entered = true;
                assert_eq!(
                    s.pc() & !1,
                    0x2000_1000,
                    "vectored to the DMA_IRQ_0 handler"
                );
                break;
            }
        }
        assert!(
            entered,
            "a completed m2m DMA transfer must dispatch the IRQ10 handler"
        );
        // The transfer really happened (both words copied before entry).
        assert_eq!(sys.bus.read32(&(), dst_addr).unwrap(), 0xCAFE_F00D);
        assert_eq!(sys.bus.read32(&(), dst_addr + 4).unwrap(), 0x1234_5678);
        assert!(sys.nvic0.is_pending(10) || sys.nvic0.is_active(10));
    }

    /// (c1) INCR_READ/WRITE = 0 keeps both pointers fixed: every unit reads
    /// the same source word and writes the same destination word, leaving
    /// the live READ_ADDR/WRITE_ADDR registers unchanged after completion.
    #[test]
    fn dma_no_increment_holds_addresses_fixed() {
        let mut sys = Rp2350System::new();
        install_idle_b_dot_loop(&mut sys);

        let src_addr = 0x2000_3000u32;
        let dst_addr = 0x2000_4000u32;
        sys.bus
            .sram_mut()
            .load(src_addr, &0xA5A5_5A5Au32.to_le_bytes());
        // Pre-fill the *next* dst slot to prove it is never written.
        sys.bus
            .sram_mut()
            .load(dst_addr + 4, &0xDEAD_DEADu32.to_le_bytes());

        program_ch0_m2m(
            &mut sys,
            src_addr,
            dst_addr,
            3,
            CTRL_EN | CTRL_DATA_SIZE_WORD | CTRL_TREQ_UNPACED, // no INCR bits
        );
        for _ in 0..5 {
            assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
        }
        // dst[0] got the (always-same) source word; dst[1] untouched.
        assert_eq!(sys.bus.read32(&(), dst_addr).unwrap(), 0xA5A5_5A5A);
        assert_eq!(sys.bus.read32(&(), dst_addr + 4).unwrap(), 0xDEAD_DEAD);
        // Live pointers must not have advanced.
        assert_eq!(
            sys.dma.read_reg(CH_READ_ADDR),
            src_addr,
            "READ_ADDR must stay fixed when INCR_READ=0"
        );
        assert_eq!(
            sys.dma.read_reg(CH_WRITE_ADDR),
            dst_addr,
            "WRITE_ADDR must stay fixed when INCR_WRITE=0"
        );
    }

    /// Global exclusive monitor: a DMA write into a granule core0 has
    /// reserved (between its LDREX and STREX) makes the STREX fail; a DMA
    /// write to the next granule does not (datasheet §2.1.6: DMA writes
    /// are monitored although the DMA itself never reserves).
    #[test]
    fn dma_write_into_a_reserved_granule_fails_the_strex() {
        const X: u32 = 0x2000_5000;
        for (dst, expect_rd) in [(X + 4, 1u32), (X + 16, 0)] {
            let mut sys = Rp2350System::new();
            // LDREX r1,[r0] ; NOP x4 ; STREX r2,r1,[r0] ; B .
            let code: [u16; 9] = [
                0xE850, 0x1F00, 0xBF00, 0xBF00, 0xBF00, 0xBF00, 0xE840, 0x1200, 0xE7FE,
            ];
            let bytes: Vec<u8> = code.iter().flat_map(|h| h.to_le_bytes()).collect();
            sys.bus.sram_mut().load(0x2000_0000, &bytes);
            sys.bus
                .sram_mut()
                .load(0x2000_3000, &0xD0D0_D0D0u32.to_le_bytes());
            let CpuCore::Arm(state) = &mut sys.core0 else {
                unreachable!();
            };
            state.reg.set_pc(0x2000_0000);
            state.reg.set_sp_main(0x2008_0000);
            state.reg.r[0] = X;
            state.reg.r[2] = 0xFF;
            // One unpaced word: runs in tick 1, after core0's LDREX.
            program_ch0_m2m(
                &mut sys,
                0x2000_3000,
                dst,
                1,
                CTRL_EN | CTRL_DATA_SIZE_WORD | CTRL_TREQ_UNPACED,
            );
            for _ in 0..8 {
                assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
            }
            assert_eq!(sys.bus.read32(&(), dst).unwrap(), 0xD0D0_D0D0);
            let CpuCore::Arm(state) = &sys.core0 else {
                unreachable!();
            };
            assert_eq!(state.reg.r[2], expect_rd, "DMA write to {dst:#x}");
        }
    }

    /// (c2) Incrementing transfers cover all three data sizes (1/2/4 bytes):
    /// each unit advances the pointers by exactly `data_size` and copies the
    /// right width. Verified by copying a byte pattern and comparing the dst
    /// region byte-for-byte.
    #[test]
    fn dma_increment_covers_all_data_sizes() {
        for &(size_bits, data_size, count) in &[
            (CTRL_DATA_SIZE_BYTE, 1u32, 6u32),
            (CTRL_DATA_SIZE_HALF, 2u32, 3u32),
            (CTRL_DATA_SIZE_WORD, 4u32, 2u32),
        ] {
            let mut sys = Rp2350System::new();
            install_idle_b_dot_loop(&mut sys);

            let src_addr = 0x2000_3000u32;
            let dst_addr = 0x2000_4000u32;
            let total = (data_size * count) as usize;
            let pattern: Vec<u8> = (0..total).map(|i| (0x10 + i) as u8).collect();
            sys.bus.sram_mut().load(src_addr, &pattern);

            program_ch0_m2m(
                &mut sys,
                src_addr,
                dst_addr,
                count,
                CTRL_EN | size_bits | CTRL_INCR_READ | CTRL_INCR_WRITE | CTRL_TREQ_UNPACED,
            );
            for _ in 0..(count as usize + 2) {
                assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
            }
            for (i, &b) in pattern.iter().enumerate() {
                let got = sys.bus.read8(&(), dst_addr + i as u32).unwrap();
                assert_eq!(got, b, "data_size={data_size} byte {i} mismatch");
            }
            // Pointers advanced by data_size * count.
            assert_eq!(
                sys.dma.read_reg(CH_READ_ADDR),
                src_addr + data_size * count,
                "READ_ADDR end (data_size={data_size})"
            );
            assert_eq!(
                sys.dma.read_reg(CH_WRITE_ADDR),
                dst_addr + data_size * count,
                "WRITE_ADDR end (data_size={data_size})"
            );
        }
    }

    /// (d) IRQ_QUIET = 1: the transfer still completes, but completion must
    /// NOT latch `INTR` (quiet channels suppress the per-completion IRQ).
    #[test]
    fn dma_irq_quiet_completes_without_latching_intr() {
        let mut sys = Rp2350System::new();
        install_idle_b_dot_loop(&mut sys);

        let src_addr = 0x2000_3000u32;
        let dst_addr = 0x2000_4000u32;
        sys.bus
            .sram_mut()
            .load(src_addr, &0xFEED_BEEFu32.to_le_bytes());
        sys.bus
            .sram_mut()
            .load(src_addr + 4, &0x0BAD_C0DEu32.to_le_bytes());

        program_ch0_m2m(
            &mut sys,
            src_addr,
            dst_addr,
            2,
            CTRL_EN
                | CTRL_DATA_SIZE_WORD
                | CTRL_INCR_READ
                | CTRL_INCR_WRITE
                | CTRL_TREQ_UNPACED
                | CTRL_IRQ_QUIET,
        );
        for _ in 0..4 {
            assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
        }
        // Data moved...
        assert_eq!(sys.bus.read32(&(), dst_addr).unwrap(), 0xFEED_BEEF);
        assert_eq!(sys.bus.read32(&(), dst_addr + 4).unwrap(), 0x0BAD_C0DE);
        assert!(!sys.dma.has_active_channels(), "channel completed");
        // ...but no interrupt latched.
        assert_eq!(
            sys.dma.read_reg(0x400) & 1,
            0,
            "IRQ_QUIET completion must not latch INTR"
        );
    }

    // -- peripheral DMA (UART) + DREQ pacing ----------

    /// Build a CTRL TREQ_SEL field (bits 17..22) for the given DREQ index.
    fn ctrl_treq(sel: u8) -> u32 {
        (sel as u32) << 17
    }

    /// (a) Headline TX E2E: a mem→UART0_DR channel paced by `DREQ_UART0_TX`
    /// pushes one source byte per step into the TX FIFO; on completion it
    /// latches `INTR` → `settle_dma_irqs` pends NVIC IRQ10 → the DMA_IRQ_0
    /// handler is dispatched (Thread → Handler). Proves the full
    /// DREQ-paced-transfer → INTR → NVIC → exception path.
    #[test]
    fn dma_tx_paced_to_uart0_dr_completes_and_dispatches_irq10() {
        let mut sys = Rp2350System::new();
        sys.periph.uart0.write(0x48, 3);
        install_idle_b_dot_loop(&mut sys);

        // DMA_IRQ_0 handler at 0x2000_1000 (`BX LR`); vector at VTOR + 0x68
        // (exception number 16 + 10 = 26 → offset 26*4).
        sys.bus
            .sram_mut()
            .load(0x2000_1000, &0x4770u16.to_le_bytes());
        let handler_addr: u32 = 0x2000_1001;
        sys.bus
            .sram_mut()
            .load(0x2000_2068, &handler_addr.to_le_bytes());
        sys.scs0.write(0xD08, 0x2000_2000); // VTOR
        sys.nvic0.write_reg(0x100, 1 << 10); // ISER0: enable IRQ 10
        sysbus_write32(&mut sys, DMA_BASE + 0x404, 1); // INTE0 bit0

        // Source bytes in SRAM; N = 4 (<= TX_FIFO_SIZE so DREQ never gates).
        let payload = [0xDEu8, 0xAD, 0xBE, 0xEF];
        let src_addr = 0x2000_3000u32;
        sys.bus.sram_mut().load(src_addr, &payload);

        // mem→UART0_DR: INCR_READ (src walks), no INCR_WRITE (DR fixed),
        // byte size, paced by DREQ_UART0_TX.
        program_ch0_m2m(
            &mut sys,
            src_addr,
            UART0_BASE, // UARTDR @ offset 0x000
            payload.len() as u32,
            CTRL_EN | CTRL_DATA_SIZE_BYTE | CTRL_INCR_READ | ctrl_treq(DREQ_UART0_TX),
        );

        let mut entered = false;
        for _ in 0..32 {
            assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
            let CpuCore::Arm(s) = &sys.core0 else {
                unreachable!()
            };
            if s.mode() == ExecMode::Handler {
                entered = true;
                assert_eq!(s.pc() & !1, 0x2000_1000, "vectored to DMA_IRQ_0 handler");
                break;
            }
        }
        assert!(
            entered,
            "DREQ-paced mem→UART_TX completion must dispatch the IRQ10 handler"
        );
        // The bytes really reached the TX FIFO, in order.
        assert_eq!(sys.periph.uart0.drain_tx(), payload.to_vec());
        // Read pointer walked the whole payload; channel went idle.
        assert_eq!(
            sys.dma.read_reg(CH_READ_ADDR),
            src_addr + payload.len() as u32
        );
        assert!(!sys.dma.has_active_channels(), "channel completed");
        assert!(sys.nvic0.is_pending(10) || sys.nvic0.is_active(10));
    }

    /// (b) TX backpressure: with TRANS_COUNT > TX_FIFO_SIZE the channel fills
    /// the 32-deep FIFO, then `DREQ_UART0_TX` deasserts (no host drain) and
    /// the channel parks — remaining/read_addr freeze and no `INTR` latches.
    #[test]
    fn dma_tx_paced_stalls_when_fifo_full() {
        let mut sys = Rp2350System::new();
        sys.periph.uart0.write(0x48, 3);
        install_idle_b_dot_loop(&mut sys);

        const TX_FIFO_SIZE: u32 = 32;
        let count = TX_FIFO_SIZE + 8; // 40 > FIFO depth
        let src_addr = 0x2000_3000u32;
        let pattern: Vec<u8> = (0..count).map(|i| i as u8).collect();
        sys.bus.sram_mut().load(src_addr, &pattern);

        program_ch0_m2m(
            &mut sys,
            src_addr,
            UART0_BASE,
            count,
            CTRL_EN | CTRL_DATA_SIZE_BYTE | CTRL_INCR_READ | ctrl_treq(DREQ_UART0_TX),
        );

        // Run well past what would be needed if it never stalled.
        for _ in 0..(count as usize * 2) {
            assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
        }

        // Exactly TX_FIFO_SIZE bytes moved; the rest are parked.
        assert!(sys.dma.has_active_channels(), "channel must still be busy");
        assert_eq!(
            sys.dma.read_reg(CH_TRANS_COUNT),
            count - TX_FIFO_SIZE,
            "remaining must freeze once the TX FIFO fills"
        );
        assert_eq!(
            sys.dma.read_reg(CH_READ_ADDR),
            src_addr + TX_FIFO_SIZE,
            "read pointer must freeze on stall"
        );
        assert_eq!(
            sys.dma.read_reg(0x400) & 1,
            0,
            "stalled channel must not latch INTR"
        );
        // The FIFO holds exactly the first 32 bytes.
        assert_eq!(
            sys.periph.uart0.drain_tx(),
            pattern[..TX_FIFO_SIZE as usize].to_vec()
        );
    }

    /// (c) RX paced + destructive read: a UART0_DR→mem channel paced by
    /// `DREQ_UART0_RX` drains the RX FIFO one byte per step (each unit pops
    /// the FIFO via the destructive `read_dr`); once the RX FIFO empties the
    /// DREQ deasserts and the channel parks short of completion.
    #[test]
    fn dma_rx_paced_drains_uart0_rx_then_stalls() {
        let mut sys = Rp2350System::new();
        sys.periph.uart0.write(0x48, 3);
        install_idle_b_dot_loop(&mut sys);

        sys.periph.uart0.write(0x02C, 1 << 4); // LCR_H.FEN
        let rx_bytes = *b"RX!";
        for &b in &rx_bytes {
            sys.periph.uart0.inject_rx(b);
        }

        let dst_addr = 0x2000_4000u32;
        // Sentinel one past the bytes we expect, to prove it is never written.
        sys.bus
            .sram_mut()
            .load(dst_addr + rx_bytes.len() as u32, &[0x99]);

        // UART0_DR→mem: no INCR_READ (DR fixed), INCR_WRITE (dst walks),
        // byte size, paced by DREQ_UART0_RX. COUNT deliberately exceeds the
        // injected byte count so we observe the stall, not completion.
        let count = rx_bytes.len() as u32 + 2;
        program_ch0_m2m(
            &mut sys,
            UART0_BASE,
            dst_addr,
            count,
            CTRL_EN | CTRL_DATA_SIZE_BYTE | CTRL_INCR_WRITE | ctrl_treq(DREQ_UART0_RX),
        );

        for _ in 0..16 {
            assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
        }

        // The injected bytes landed in SRAM in order.
        for (i, &b) in rx_bytes.iter().enumerate() {
            assert_eq!(
                sys.bus.read8(&(), dst_addr + i as u32).unwrap(),
                b,
                "dst byte {i}"
            );
        }
        // Sentinel untouched; RX FIFO drained; channel parked (not complete).
        assert_eq!(
            sys.bus
                .read8(&(), dst_addr + rx_bytes.len() as u32)
                .unwrap(),
            0x99,
            "byte past the drained data must stay untouched"
        );
        assert!(
            !sys.periph.uart0.rx_available(),
            "RX FIFO must be fully popped"
        );
        assert!(
            sys.dma.has_active_channels(),
            "channel must park, not complete"
        );
        assert_eq!(
            sys.dma.read_reg(CH_TRANS_COUNT),
            count - rx_bytes.len() as u32,
            "only as many units as RX bytes may run"
        );
        assert_eq!(
            sys.dma.read_reg(CH_READ_ADDR),
            UART0_BASE,
            "DR pointer stays fixed"
        );
        assert_eq!(sys.dma.read_reg(0x400) & 1, 0, "no completion → no INTR");
    }

    /// (d) Regression: the RP2040 UART DREQ numbers (20..23) must NOT pace an
    /// RP2350 channel — those bits are never asserted by `assemble_dreq`
    /// (which uses the RP2350 indices 28..31), so a channel programmed with
    /// the old numbers parks forever.
    #[test]
    fn dma_rp2040_uart_dreq_numbers_never_pace_rp2350() {
        for rp2040_uart_dreq in 20u8..=23 {
            let mut sys = Rp2350System::new();
            install_idle_b_dot_loop(&mut sys);

            let src_addr = 0x2000_3000u32;
            sys.bus.sram_mut().load(src_addr, &[0xAA, 0xBB, 0xCC, 0xDD]);
            program_ch0_m2m(
                &mut sys,
                src_addr,
                UART0_BASE,
                4,
                CTRL_EN | CTRL_DATA_SIZE_BYTE | CTRL_INCR_READ | ctrl_treq(rp2040_uart_dreq),
            );

            for _ in 0..16 {
                assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
            }

            assert!(
                sys.dma.has_active_channels(),
                "TREQ_SEL={rp2040_uart_dreq} (RP2040 number) must never become ready"
            );
            assert_eq!(
                sys.dma.read_reg(CH_TRANS_COUNT),
                4,
                "no units may run for TREQ_SEL={rp2040_uart_dreq}"
            );
            assert_eq!(
                sys.dma.read_reg(CH_READ_ADDR),
                src_addr,
                "read pointer frozen"
            );
            assert_eq!(sys.dma.read_reg(0x400) & 1, 0, "no INTR");
            assert!(
                sys.periph.uart0.drain_tx().is_empty(),
                "nothing pushed to TX FIFO"
            );
        }
    }

    /// (e) Paced liveness: a channel whose DREQ never asserts (here
    /// `DREQ_UART0_RX` with an empty RX FIFO) makes zero progress within a
    /// bounded number of ticks — remaining/INTR/FIFO all stay put.
    #[test]
    fn dma_paced_channel_without_dreq_makes_no_progress() {
        let mut sys = Rp2350System::new();
        sys.periph.uart0.write(0x48, 3);
        install_idle_b_dot_loop(&mut sys);

        let dst_addr = 0x2000_4000u32;
        sys.bus.sram_mut().load(dst_addr, &[0x77, 0x77, 0x77]);
        program_ch0_m2m(
            &mut sys,
            UART0_BASE,
            dst_addr,
            3,
            CTRL_EN | CTRL_DATA_SIZE_BYTE | CTRL_INCR_WRITE | ctrl_treq(DREQ_UART0_RX),
        );

        for _ in 0..16 {
            assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
        }

        assert!(sys.dma.has_active_channels(), "channel parks with no DREQ");
        assert_eq!(sys.dma.read_reg(CH_TRANS_COUNT), 3, "no units ran");
        assert_eq!(sys.dma.read_reg(0x400) & 1, 0, "no INTR");
        // Destination untouched.
        assert_eq!(sys.bus.read8(&(), dst_addr).unwrap(), 0x77);
    }

    /// A DMA write to a UART *register* (not the DR) through an APB atomic
    /// alias must honor the decoded `WriteKind`, matching the CPU `SystemBus`
    /// path and RP2040's DMA bus: a SET-alias write OR-s the mask into the
    /// current value instead of replacing the register (codex P2). The DR is
    /// exempt (it is a FIFO push), so this exercises UARTIMSC (offset 0x038);
    /// SET alias is at base + 0x2000.
    #[test]
    fn dma_bus_honors_apb_alias_write_kind_on_uart_register() {
        let mut sys = Rp2350System::new();
        // Seed UART0 IMSC = 0x01.
        sys.periph.uart0.write(0x038, 0x01);
        {
            let mut dbus = sys.make_dma_bus();
            let set_alias = UART0_BASE + 0x2000 + 0x038;
            assert!(dbus.write32(set_alias, 0x04), "UART register write routed");
        }
        assert_eq!(
            sys.periph.uart0.read(0x038),
            0x05,
            "DMA SET-alias write must OR (0x01 | 0x04), not replace with 0x04"
        );
    }

    /// `decode_mmio` must classify any address in the DMA window — base
    /// block plus its three atomic aliases (0x5000_0000..0x5000_8000) —
    /// as `MmioRegion::Dma`, normalising the offset into the 0x000..0xFFF
    /// base block. Anything past the alias region falls through to `Other`.
    #[test]
    fn decode_mmio_dma_window() {
        assert!(matches!(
            decode_mmio(0x5000_0000),
            MmioRegion::Dma {
                offset: 0,
                write_kind: WriteKind::Normal
            }
        ));
        assert!(matches!(
            decode_mmio(0x5000_0468),
            MmioRegion::Dma {
                offset: 0x468,
                write_kind: WriteKind::Normal
            }
        ));
        assert!(matches!(
            decode_mmio(0x5000_0FFC),
            MmioRegion::Dma { offset: 0xFFC, .. }
        ));
        // Atomic-alias sub-windows decode to Dma with the offset
        // normalised back into the base block.
        assert!(matches!(
            decode_mmio(0x5000_1000),
            MmioRegion::Dma {
                offset: 0,
                write_kind: WriteKind::Xor
            }
        ));
        assert!(matches!(
            decode_mmio(0x5000_3FFC),
            MmioRegion::Dma {
                offset: 0xFFC,
                write_kind: WriteKind::Clr
            }
        ));
        // Past both sets of DMA aliases.
        assert!(!matches!(decode_mmio(0x5000_8000), MmioRegion::Dma { .. }));
    }

    #[test]
    fn decode_mmio_xip_aux_fifo() {
        assert_eq!(decode_mmio(0x5050_0004), MmioRegion::XipAux { offset: 4 });
        assert_eq!(decode_mmio(0x5050_0008), MmioRegion::XipAux { offset: 8 });
    }

    /// #2: the DMA atomic-alias sub-windows (XOR/SET/CLR at
    /// +0x1000/+0x2000/+0x3000) must decode to the base register offset
    /// with the matching `WriteKind`. Example: INTE0 SET alias.
    #[test]
    fn decode_mmio_dma_atomic_alias() {
        assert_eq!(
            decode_mmio(0x5000_2404),
            MmioRegion::Dma {
                offset: 0x404,
                write_kind: WriteKind::Set
            },
            "0x5000_2404 = INTE0 SET alias"
        );
        assert_eq!(
            decode_mmio(0x5000_3404),
            MmioRegion::Dma {
                offset: 0x404,
                write_kind: WriteKind::Clr
            },
            "0x5000_3404 = INTE0 CLR alias"
        );
        assert_eq!(
            decode_mmio(0x5000_1404),
            MmioRegion::Dma {
                offset: 0x404,
                write_kind: WriteKind::Xor
            },
            "0x5000_1404 = INTE0 XOR alias"
        );
    }

    /// #2 end-to-end: a write through a DMA atomic-alias address via the
    /// real `SystemBus` MMIO path must apply the alias semantics (SET=OR,
    /// CLR=AND-NOT, XOR=toggle) to the targeted register — here INTE0.
    /// Proves the decode extension plus the existing `write_kind` write
    /// path combine to make `hw_set_bits`-style accesses effective.
    #[test]
    fn dma_atomic_alias_set_clr_xor_apply_via_system_bus() {
        let mut sys = Rp2350System::new();
        // Seed INTE0 = 0x0003 through the normal (base) address.
        sysbus_write32(&mut sys, 0x5000_0404, 0x0003);
        assert_eq!(sys.dma.read_reg(0x404), 0x0003);

        // SET alias: OR in bits 2,3 → 0x000F.
        sysbus_write32(&mut sys, 0x5000_2404, 0x000C);
        assert_eq!(sys.dma.read_reg(0x404), 0x000F, "SET alias must OR");

        // CLR alias: clear bits 0,1 → 0x000C.
        sysbus_write32(&mut sys, 0x5000_3404, 0x0003);
        assert_eq!(sys.dma.read_reg(0x404), 0x000C, "CLR alias must AND-NOT");

        // XOR alias: toggle bit 2 → 0x0008.
        sysbus_write32(&mut sys, 0x5000_1404, 0x0004);
        assert_eq!(sys.dma.read_reg(0x404), 0x0008, "XOR alias must toggle");
    }

    /// The expanded atomic-alias decode must normalise *per-channel* register
    /// offsets too, not just the global interrupt block: the SET alias of CH0
    /// CTRL_TRIG (0x00C) lands at 0x5000_200C, and the CLR alias of CH1
    /// READ_ADDR (0x040) at 0x5000_3040 — both must decode to the base offset
    /// with the right `WriteKind`.
    #[test]
    fn decode_mmio_dma_per_channel_atomic_alias() {
        assert!(matches!(
            decode_mmio(0x5000_200C),
            MmioRegion::Dma {
                offset: 0x00C,
                write_kind: WriteKind::Set
            }
        ));
        assert!(matches!(
            decode_mmio(0x5000_3040),
            MmioRegion::Dma {
                offset: 0x040,
                write_kind: WriteKind::Clr
            }
        ));
        assert!(matches!(
            decode_mmio(0x5000_1000),
            MmioRegion::Dma {
                offset: 0x000,
                write_kind: WriteKind::Xor
            }
        ));
    }

    #[test]
    fn timer0_and_timer1_are_independent() {
        let mut sys = Rp2350System::new();
        sys.periph.timer0.write(Tick(0), 0x10, 100); // arm TIMER0 alarm0
        assert!(sys.periph.timer0.has_armed_alarms());
        assert!(!sys.periph.timer1.has_armed_alarms());
        sys.periph.timer1.write(Tick(0), 0x14, 200); // arm TIMER1 alarm1
        assert!(sys.periph.timer1.has_armed_alarms());
        // Disarming TIMER0 must not affect TIMER1.
        sys.periph.timer0.write(Tick(0), 0x20, 0x01);
        assert!(!sys.periph.timer0.has_armed_alarms());
        assert!(sys.periph.timer1.has_armed_alarms());
    }

    // ------------------------------------------------------------------------
    // NVIC + exception integration smoke tests.
    // ------------------------------------------------------------------------

    /// Drive a complete IRQ flow without involving the toolchain:
    /// arm TIMER0 alarm0 + enable INTE → step CPU until the timer fires →
    /// NVIC pending → exception entry stacks frame, jumps to handler →
    /// BX LR with EXC_RETURN unwinds back to the original thread PC.
    ///
    /// The fixture executes a single NOP in a tight loop, which keeps PC
    /// stable so we can recover the pre-exception value after the return.
    #[test]
    fn timer_irq_takes_exception_and_returns_to_thread() {
        let mut sys = Rp2350System::new();
        install_b_dot_loop_and_handler(&mut sys);

        // Arm TIMER0 alarm0 for a near-future tick. INTE bit 0 routes it
        // to IRQ0 once the alarm fires. Target = 1 us (150 ticks at
        // 150 MHz) so the test stays small but still requires the timer
        // counter to advance past the arm point.
        sys.periph.timer0.write(Tick(0), 0x040, 0x01); // INTE.alarm0
        sys.periph.timer0.write(Tick(0), 0x010, 1); // ALARM0 target (1 us)

        // Step until the IRQ takes us out of the "B ." loop. The "B ."
        // self-branch costs 1 step per us at the 1 MHz timer rate.
        let mut entered = false;
        for _ in 0..400 {
            assert!(sys.step_one(), "halted early: {:?}", sys.halt_reason());
            let CpuCore::Arm(s) = &sys.core0 else {
                unreachable!()
            };
            if s.mode() == ExecMode::Handler {
                entered = true;
                assert_eq!(s.pc() & !1, 0x2000_1000, "handler PC");
                assert_eq!(s.exception_number, 16, "IPSR = IRQ0 exception number");
                assert!(sys.nvic0.is_active(0), "NVIC IABR bit set during handler");
                assert!(!sys.nvic0.is_pending(0), "pending cleared on entry");
                break;
            }
        }
        assert!(entered, "exception entry never happened");

        // Step the handler body (LDR, LDR, MOVS, STR, MOVS, STR) then BX LR.
        // The BX LR's EXC_RETURN sentinel unwinds us back to Thread mode.
        // The handler also W1C-clears INTR and zeros INTF, so the level-
        // sensitive INTS line drops to 0 before the post-step settle path.
        for _ in 0..6 {
            assert!(
                sys.step_one(),
                "handler step halted: {:?}",
                sys.halt_reason()
            );
        }
        // Final step: BX LR with EXC_RETURN.
        assert!(sys.step_one(), "BX LR step halted: {:?}", sys.halt_reason());
        let CpuCore::Arm(s) = &sys.core0 else {
            unreachable!()
        };
        assert_eq!(s.mode(), ExecMode::Thread, "back in Thread mode");
        assert_eq!(s.exception_number, 0, "IPSR cleared on Thread return");
        assert_eq!(s.pc(), 0x2000_0000, "PC restored to the thread loop");
        assert_eq!(s.lr(), 0xDEAD_BEEF, "LR restored from stack frame");
        assert!(!sys.nvic0.is_active(0), "NVIC active bit cleared on return");
    }

    /// Once the alarm fires the timer transitions to disarmed, so the
    /// IRQ must dispatch exactly once even if `step_one` runs forever.
    #[test]
    fn timer_irq_dispatches_only_once_per_alarm() {
        let mut sys = Rp2350System::new();
        install_b_dot_loop_and_handler(&mut sys);
        sys.periph.timer0.write(Tick(0), 0x040, 0x01);
        sys.periph.timer0.write(Tick(0), 0x010, 1);

        let mut entries = 0u32;
        let mut last_mode = ExecMode::Thread;
        for _ in 0..600 {
            sys.step_one();
            let CpuCore::Arm(s) = &sys.core0 else {
                unreachable!()
            };
            if s.mode() == ExecMode::Handler && last_mode == ExecMode::Thread {
                entries += 1;
            }
            last_mode = s.mode();
        }
        assert_eq!(entries, 1, "alarm0 must IRQ exactly once after disarm");
    }

    /// PRIMASK must block IRQ dispatch even after the alarm fires and
    /// pends the NVIC bit. Clearing PRIMASK then re-enables dispatch.
    #[test]
    fn primask_blocks_timer_irq_then_releases() {
        let mut sys = Rp2350System::new();
        install_b_dot_loop_and_handler(&mut sys);
        let CpuCore::Arm(state) = &mut sys.core0 else {
            unreachable!();
        };
        state.reg.primask = true; // mask interrupts
        sys.periph.timer0.write(Tick(0), 0x040, 0x01);
        sys.periph.timer0.write(Tick(0), 0x010, 1);

        for _ in 0..400 {
            sys.step_one();
            let CpuCore::Arm(s) = &sys.core0 else {
                unreachable!()
            };
            assert_eq!(s.mode(), ExecMode::Thread, "PRIMASK must keep us in Thread");
        }
        assert!(sys.nvic0.is_pending(0), "IRQ still pending while masked");

        // Drop PRIMASK; next step must take the exception.
        let CpuCore::Arm(state) = &mut sys.core0 else {
            unreachable!();
        };
        state.reg.primask = false;
        let mut entered = false;
        for _ in 0..4 {
            sys.step_one();
            let CpuCore::Arm(s) = &sys.core0 else {
                unreachable!()
            };
            if s.mode() == ExecMode::Handler {
                entered = true;
                break;
            }
        }
        assert!(entered, "IRQ must dispatch after PRIMASK cleared");
    }

    /// BASEPRI=0x40 blocks priority-4-and-above IRQs. With IRQ0 at
    /// priority 4 (0x40), the timer IRQ stays pending; lowering IRQ0's
    /// priority to 3 (0x30) lets it dispatch.
    #[test]
    fn basepri_blocks_irq_then_priority_drop_dispatches() {
        let mut sys = Rp2350System::new();
        install_b_dot_loop_and_handler(&mut sys);
        let CpuCore::Arm(state) = &mut sys.core0 else {
            unreachable!();
        };
        state.reg.basepri = 0x40; // block priority >= 4

        // IPR0 byte 0 = IRQ0 priority. 0x40 → level 4 (== BASEPRI level).
        sys.nvic0.write_reg(0x400, 0x40);

        // Arm + fire IRQ0 via INTF (deterministic).
        sys.periph.timer0.write(Tick(0), 0x040, 0x01);
        sys.periph.timer0.write(Tick(0), 0x044, 0x01);

        for _ in 0..400 {
            sys.step_one();
            let CpuCore::Arm(s) = &sys.core0 else {
                unreachable!()
            };
            assert_eq!(s.mode(), ExecMode::Thread, "BASEPRI must block dispatch");
        }
        assert!(
            sys.nvic0.is_pending(0),
            "IRQ still pending while BASEPRI blocks"
        );

        // Drop IRQ0's priority to 3 (more important than BASEPRI level 4).
        sys.nvic0.write_reg(0x400, 0x30);
        let mut entered = false;
        for _ in 0..8 {
            sys.step_one();
            let CpuCore::Arm(s) = &sys.core0 else {
                unreachable!()
            };
            if s.mode() == ExecMode::Handler {
                entered = true;
                break;
            }
        }
        assert!(entered, "lowering IRQ priority below BASEPRI must dispatch");
    }

    /// FAULTMASK=1 blocks every programmable IRQ (MVP doesn't model
    /// HardFault/NMI). Clearing FAULTMASK re-enables dispatch.
    #[test]
    fn faultmask_blocks_irq_then_release_dispatches() {
        let mut sys = Rp2350System::new();
        install_b_dot_loop_and_handler(&mut sys);
        let CpuCore::Arm(state) = &mut sys.core0 else {
            unreachable!();
        };
        state.reg.faultmask = true;

        sys.periph.timer0.write(Tick(0), 0x040, 0x01);
        sys.periph.timer0.write(Tick(0), 0x044, 0x01);

        for _ in 0..400 {
            sys.step_one();
            let CpuCore::Arm(s) = &sys.core0 else {
                unreachable!()
            };
            assert_eq!(s.mode(), ExecMode::Thread, "FAULTMASK must block dispatch");
        }
        assert!(sys.nvic0.is_pending(0));

        let CpuCore::Arm(state) = &mut sys.core0 else {
            unreachable!();
        };
        state.reg.faultmask = false;
        let mut entered = false;
        for _ in 0..8 {
            sys.step_one();
            let CpuCore::Arm(s) = &sys.core0 else {
                unreachable!()
            };
            if s.mode() == ExecMode::Handler {
                entered = true;
                break;
            }
        }
        assert!(entered, "clearing FAULTMASK must dispatch");
    }

    /// FAULTMASK is auto-cleared by exception return (ARMv8-M B3.3.4) —
    /// since the MVP only models programmable IRQs (priority >= 0), every
    /// modelled return must clear it.
    ///
    /// End-to-end version: install a handler that *itself* raises FAULTMASK
    /// via `CPSID f`, then runs `BX LR`. After the exception return the
    /// auto-clear must observe FAULTMASK back at false.
    #[test]
    fn faultmask_auto_clears_on_exception_return() {
        let mut sys = Rp2350System::new();
        // Thread: `B .` at 0x20000000 — keeps PC stable so we can detect the
        // handler entry/exit by mode transitions.
        sys.bus.sram_mut().load(0x2000_0000, &[0xFE, 0xE7]);
        // Handler at 0x20001000 — like `install_timer0_irq0_handler` but
        // prefixed with `CPSID f` so FAULTMASK is set during execution.
        // The handler then W1C-clears TIMER0 INTR/INTF (so the level-sensitive
        // INTS line drops before BX LR) and returns. After return the
        // auto-clear path in `exception_return` must observe FAULTMASK==false.
        //
        // Layout (literals at +0x18/+0x1C; LDR literal_base = (PC+4) & ~3):
        //   +0x00 B671  CPSID f
        //   +0x02 4805  LDR R0,[PC,#20]   ; base 0x...1004 + 20 = 0x...1018
        //   +0x04 4A05  LDR R2,[PC,#20]   ; base 0x...1008 + 20 = 0x...101C
        //   +0x06 2101  MOVS R1,#1
        //   +0x08 6001  STR R1,[R0]       ; INTR W1C
        //   +0x0A 2100  MOVS R1,#0
        //   +0x0C 6011  STR R1,[R2]       ; INTF := 0
        //   +0x0E 4770  BX LR             ; EXC_RETURN → auto-clear FAULTMASK
        //   +0x10..+0x16  NOPs (literal pool padding)
        //   +0x18 0x400B_003C  TIMER0_INTR
        //   +0x1C 0x400B_0044  TIMER0_INTF
        let handler_words: [u16; 12] = [
            0xB671, // CPSID f
            0x4805, // LDR R0, [PC, #20]
            0x4A05, // LDR R2, [PC, #20]
            0x2101, // MOVS R1, #1
            0x6001, // STR R1, [R0]
            0x2100, // MOVS R1, #0
            0x6011, // STR R1, [R2]
            0x4770, // BX LR
            0xBF00, // NOP (padding)
            0xBF00, // NOP
            0xBF00, // NOP
            0xBF00, // NOP
        ];
        for (i, &hw) in handler_words.iter().enumerate() {
            sys.bus
                .sram_mut()
                .load(0x2000_1000 + (i as u32) * 2, &hw.to_le_bytes());
        }
        sys.bus
            .sram_mut()
            .load(0x2000_1018, &0x400B_003Cu32.to_le_bytes()); // INTR
        sys.bus
            .sram_mut()
            .load(0x2000_101C, &0x400B_0044u32.to_le_bytes()); // INTF
        // Vector table at 0x20002000, IRQ0 vector at +0x40.
        let handler_addr: u32 = 0x2000_1001;
        sys.bus
            .sram_mut()
            .load(0x2000_2040, &handler_addr.to_le_bytes());
        sys.scs0.write(0xD08, 0x2000_2000);
        sys.nvic0.write_reg(0x100, 1); // enable IRQ0

        let CpuCore::Arm(state) = &mut sys.core0 else {
            unreachable!();
        };
        state.reg.set_pc(0x2000_0000);
        state.reg.set_sp_main(0x2008_0000);
        state.reg.set_lr(0xDEAD_BEEF);
        assert!(!state.reg.faultmask, "precondition: FAULTMASK starts clear");

        // Fire TIMER0 alarm0 → IRQ0.
        sys.periph.timer0.write(Tick(0), 0x040, 0x01); // INTE.alarm0
        sys.periph.timer0.write(Tick(0), 0x010, 1); // ALARM0 target (1 us)

        // Step until the handler executes CPSID f and we can observe
        // FAULTMASK == true during Handler mode. Without this checkpoint
        // the test would not prove the handler actually raised FAULTMASK
        // before the return, so the post-return clear could be vacuous.
        let mut saw_faultmask_set_in_handler = false;
        let mut saw_thread_after_handler = false;
        let mut was_handler = false;
        for _ in 0..400 {
            assert!(sys.step_one(), "halted early: {:?}", sys.halt_reason());
            let CpuCore::Arm(s) = &sys.core0 else {
                unreachable!()
            };
            if s.mode() == ExecMode::Handler {
                was_handler = true;
                if s.reg.faultmask {
                    saw_faultmask_set_in_handler = true;
                }
            } else if was_handler && s.mode() == ExecMode::Thread {
                saw_thread_after_handler = true;
                break;
            }
        }
        assert!(
            saw_faultmask_set_in_handler,
            "handler must have raised FAULTMASK via CPSID f before BX LR"
        );
        assert!(saw_thread_after_handler, "exception return never observed");

        let CpuCore::Arm(s) = &sys.core0 else {
            unreachable!()
        };
        assert_eq!(s.mode(), ExecMode::Thread);
        assert!(
            !s.reg.faultmask,
            "exception return must auto-clear FAULTMASK (ARMv8-M B3.3.4)"
        );
    }

    #[test]
    fn basepri_blocks_wfe_wake_at_the_threshold() {
        let mut sys = Rp2350System::new();
        install_b_dot_loop_and_handler(&mut sys);

        let CpuCore::Arm(state) = &mut sys.core0 else {
            unreachable!()
        };
        state.reg.basepri = 0x10; // very restrictive (block everything down to prio 1)
        sys.wfe_sleeping[0] = true;

        sys.nvic0.write_reg(0x400, 0x10);

        sys.periph.timer0.write(Tick(0), 0x040, 0x01);
        sys.periph.timer0.write(Tick(0), 0x044, 0x01);

        assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
        assert!(sys.wfe_sleeping[0]);
        assert!(sys.nvic0.is_pending(0));
        let CpuCore::Arm(s) = &sys.core0 else {
            unreachable!()
        };
        assert_eq!(
            s.mode(),
            ExecMode::Thread,
            "BASEPRI must keep dispatch blocked"
        );
    }

    /// VECTACTIVE in ICSR must mirror the running exception number.
    #[test]
    fn icsr_vectactive_reflects_active_exception() {
        let mut sys = Rp2350System::new();
        // Push exception 17 (== IRQ1) onto the active stack manually.
        sys.scs0.push_active(17);
        let icsr = sys.scs0.read(0xD04);
        assert_eq!(icsr & 0x1FF, 17);
    }

    // ------------------------------------------------------------------------
    // TIMER → NVIC routing is INTS-based level-sensitive.
    //
    // The TIMER's IRQ line into the NVIC follows
    //     INTS = (INTR & INTE) | INTF
    // as a level-sensitive signal, not a one-shot edge. The previous step
    // implementation forwarded only the *fire mask returned by `Timer::step`,
    // which dropped three real cases:
    //
    //   1. INTE was 0 when an alarm fired (raw INTR latched but no pending),
    //      then software set INTE=1 later — pending must now appear.
    //   2. Software set INTF directly with no alarm — Timer::step returns 0
    //      yet INTS becomes non-zero.
    //   3. The same as (2) but with no alarms ever armed — the previous
    //      `has_armed_alarms()` guard short-circuited the whole settle path.
    //
    // These three tests pin down the level-sensitive behaviour. They mirror
    // RP2040's `settle_timer_irqs` (see soc/rp2040/src/system.rs).
    // ------------------------------------------------------------------------

    /// IRQ0 handler that clears TIMER0 alarm0's level-sensitive source
    /// before returning, then BX LR. Required by the level-sensitive INTS→
    /// NVIC routing (RP2350 datasheet §12.8): without clearing INTR (W1C)
    /// and INTF, INTS stays high and the IRQ re-pends on exception return
    /// — which is exactly the real-hardware behaviour the routing models.
    ///
    /// Encoded as Thumb halfwords with a literal pool past the BX LR:
    ///
    /// ```text
    /// 0x20001000: LDR R0, [PC, #16]   ; R0 = &TIMER0_INTR (0x400B003C)
    /// 0x20001002: LDR R2, [PC, #20]   ; R2 = &TIMER0_INTF (0x400B0044)
    /// 0x20001004: MOVS R1, #1
    /// 0x20001006: STR  R1, [R0]       ; *INTR = 1 (W1C clears alarm0 bit)
    /// 0x20001008: MOVS R1, #0
    /// 0x2000100A: STR  R1, [R2]       ; *INTF = 0
    /// 0x2000100C: BX   LR             ; EXC_RETURN sentinel
    /// 0x2000100E: NOP
    /// 0x20001010: NOP                 ; pad to align literal pool
    /// 0x20001012: NOP
    /// 0x20001014: .word 0x400B003C    ; TIMER0_INTR
    /// 0x20001018: .word 0x400B0044    ; TIMER0_INTF
    /// ```
    fn install_timer0_irq0_handler(sys: &mut Rp2350System) {
        let handler_words: [u16; 8] = [
            0x4804, // LDR R0, [PC, #16]
            0x4A05, // LDR R2, [PC, #20]
            0x2101, // MOVS R1, #1
            0x6001, // STR R1, [R0]
            0x2100, // MOVS R1, #0
            0x6011, // STR R1, [R2]
            0x4770, // BX LR
            0xBF00, // NOP (pad)
        ];
        for (i, &hw) in handler_words.iter().enumerate() {
            sys.bus
                .sram_mut()
                .load(0x2000_1000 + (i as u32) * 2, &hw.to_le_bytes());
        }
        // Literal pool aligned to 4 (next word past 0x2000100E is 0x20001010,
        // but PC-relative load at 0x20001000 uses literal_base = 0x20001004,
        // so target 0x20001014 = imm8 4 (= #16). Pad halfwords 0x20001010/12
        // are NOPs above.)
        sys.bus
            .sram_mut()
            .load(0x2000_1010, &0xBF00u16.to_le_bytes());
        sys.bus
            .sram_mut()
            .load(0x2000_1012, &0xBF00u16.to_le_bytes());
        sys.bus
            .sram_mut()
            .load(0x2000_1014, &0x400B_003Cu32.to_le_bytes()); // INTR
        sys.bus
            .sram_mut()
            .load(0x2000_1018, &0x400B_0044u32.to_le_bytes()); // INTF
    }

    /// Helper: drop an infinite `B .` thread loop + an IRQ-clearing handler
    /// for TIMER0 alarm0 at the usual fixture addresses, prime VTOR, and
    /// enable IRQ0. The handler clears both INTR (W1C) and INTF so that the
    /// level-sensitive INTS line drops before exception return — matching
    /// what real firmware would do. Without the clear, the level-sensitive
    /// routing would correctly re-pend on every step after return.
    /// `SystemBus::probe` must predict every CPU access exactly (it is the
    /// preflight behind the no-partial-commit guarantee): same
    /// Ok / error for memory, MMIO, silent stubs and unmapped space, for
    /// every width and direction.
    #[test]
    fn system_bus_probe_agrees_with_real_accesses() {
        let addrs = [
            0x0000_0000,
            0x0000_7FFC,
            0x0000_8000,
            0x1000_0000,
            0x1040_0000,
            0x2000_0000,
            0x2008_1FFC,
            0x2008_1FFE,
            0x2008_2000,
            0x3000_0000,
            0x4001_0000, // CLOCKS
            0x4000_0000, // SYSINFO
            0x4000_8000, // SYSCFG
            0x4001_8000, // PSM
            0x4003_0000, // IO_QSPI
            0x4003_8000, // PADS_BANK0
            0x4004_0000, // PADS_QSPI
            0x400d_8000, // WATCHDOG
            0x400e_0000, // BOOTRAM SRAM
            0x400e_080c, // BOOTLOCK0
            0x5010_0000, // USB DPRAM
            0x5011_0000, // USB regs
            0x5011_2000, // USB SET alias
            0x400a_0000, // ADC
            0x400a_8000, // PWM
            0x400a_4000, // ADC zero-fill mirror
            IO_BANK0_BASE,
            UART0_BASE + 0x18, // UARTFR (no read side effect)
            TIMER0_BASE + 0x0C,
            0x5000_0000, // DMA
            0x6000_0000,
            SIO_BASE + 0x004,
            0xD000_2000,
            0xE000_ED28,
            0xE000_1000, // PPB silent stub
        ];
        for &base in &addrs {
            for addr in [base, base + 1, base + 2] {
                for width in [AccessWidth::Byte, AccessWidth::HalfWord, AccessWidth::Word] {
                    for kind in [BusAccessKind::Read, BusAccessKind::Write] {
                        let mut sys = Rp2350System::new();
                        start_clk_adc(&mut sys);
                        let mut effects = BusEffects::default();
                        let mut sb = SystemBus {
                            bus: &mut sys.bus,
                            periph: &mut sys.periph,
                            dma: &mut sys.dma,
                            monitor: &mut sys.global_monitor,
                            tick: Tick::ZERO,
                            local: CoreBusBinding {
                                arm_privileged: Some(true),
                                nvic: &mut sys.nvic0,
                                scs: &mut sys.scs0,
                                irq_mask: crate::nvic::IrqMask::default(),
                                core_id: 0,
                            },
                            effects: &mut effects,
                        };
                        let probed = sb.probe(&(), addr, width, kind);
                        let real = match (width, kind) {
                            (AccessWidth::Byte, BusAccessKind::Read) => {
                                sb.read8(&(), addr).map(|_| ())
                            }
                            (AccessWidth::HalfWord, BusAccessKind::Read) => {
                                sb.read16(&(), addr).map(|_| ())
                            }
                            (AccessWidth::Word, BusAccessKind::Read) => {
                                sb.read32(&(), addr).map(|_| ())
                            }
                            (AccessWidth::Byte, BusAccessKind::Write) => sb.write8(&(), addr, 0),
                            (AccessWidth::HalfWord, BusAccessKind::Write) => {
                                sb.write16(&(), addr, 0)
                            }
                            (AccessWidth::Word, BusAccessKind::Write) => sb.write32(&(), addr, 0),
                        };
                        assert_eq!(probed, real, "{addr:#x} {width:?} {kind:?}");
                    }
                }
            }
        }
    }

    /// A strict-alignment access (LDRD / LDM / LDREX / halfword+word
    /// STR* forms that do not use `MemU`) at a misaligned SRAM address must
    /// report the bus's `Alignment` error, not fall back to MMIO routing
    /// and report `Unmapped` (or succeed inside an MMIO window); fault step
    /// F2 delivers it as UsageFault UNALIGNED.
    #[test]
    fn misaligned_strict_access_halts_with_alignment_error() {
        for (name, insn) in [
            ("LDRD R2, R3, [R0]", [0xE9D0u16, 0x2300]),
            ("LDMIA.W R0, {R1, R2}", [0xE890, 0x0006]),
            ("STRD R2, R3, [R0]", [0xE9C0, 0x2300]),
        ] {
            let boot = |policy| {
                let mut sys = Rp2350System::new();
                let bytes: Vec<u8> = insn.iter().flat_map(|h| h.to_le_bytes()).collect();
                sys.bus.sram_mut().load(0x2000_0000, &bytes);
                let CpuCore::Arm(state) = &mut sys.core0 else {
                    unreachable!();
                };
                state.reg.set_pc(0x2000_0000);
                state.reg.set_sp_main(0x2008_0000);
                state.r[0] = 0x2000_1002;
                sys.set_fault_policy(policy);
                sys
            };
            // The raw executor error is `Alignment` (not `Unmapped`)...
            let mut raw = boot(FaultPolicy::HaltBeforeDelivery);
            assert!(!raw.step_one(), "{name} must halt before delivery");
            let reason = raw.halt_reason().unwrap();
            assert!(reason.contains("Alignment"), "{name}: {reason}");
            // ... which is delivered as UsageFault UNALIGNED (escalated:
            // UsageFault is disabled at reset).
            let mut sys = boot(FaultPolicy::Deliver);
            assert!(sys.step_one(), "{name}: {:?}", sys.halt_reason());
            assert_eq!(sys.scs0.cfsr(), crate::scs::cfsr::UNALIGNED, "{name}");
            assert_eq!(sys.scs0.hfsr(), crate::scs::hfsr::FORCED, "{name}");
            assert_eq!(sys.scs0.vectactive(), 3, "{name}");
        }
    }

    fn install_b_dot_loop_and_handler(sys: &mut Rp2350System) {
        // Thread: `B .` at 0x20000000 keeps PC stable so we can confirm
        // exception entry by observing a switch out of Thread mode.
        sys.bus.sram_mut().load(0x2000_0000, &[0xFE, 0xE7]);
        // IRQ-source-clearing handler at 0x20001000.
        install_timer0_irq0_handler(sys);
        // Vector table at 0x20002000; TIMER0_IRQ_0 = IRQ0 = exception 16,
        // vector offset 16*4 = 0x40. Handler addr has Thumb bit set.
        let handler_addr: u32 = 0x2000_1001;
        sys.bus
            .sram_mut()
            .load(0x2000_2040, &handler_addr.to_le_bytes());
        sys.scs0.write(0xD08, 0x2000_2000);
        sys.nvic0.write_reg(0x100, 1); // NVIC ISER0 bit 0 == enable IRQ0

        let CpuCore::Arm(state) = &mut sys.core0 else {
            unreachable!();
        };
        state.reg.set_pc(0x2000_0000);
        state.reg.set_sp_main(0x2008_0000);
        state.reg.set_lr(0xDEAD_BEEF);
    }

    /// Case 1: INTE=0 at fire-time, then INTE=1 later. The level-sensitive
    /// INTS becomes non-zero only after the late INTE enable, and that must
    /// raise NVIC pending and dispatch the handler.
    #[test]
    fn timer_irq_dispatches_after_inte_set_post_fire() {
        let mut sys = Rp2350System::new();
        install_b_dot_loop_and_handler(&mut sys);

        // Arm alarm0 with INTE *cleared*. The alarm will fire on its own
        // and latch raw INTR bit 0, but INTS stays 0 → no NVIC pending.
        sys.periph.timer0.write(Tick(0), 0x040, 0x00); // INTE = 0
        sys.periph.timer0.write(Tick(0), 0x010, 1); // ALARM0 target (1 us)

        // Step long enough for the alarm to elapse; PC must stay in the loop.
        for _ in 0..400 {
            assert!(sys.step_one(), "halted early: {:?}", sys.halt_reason());
            let CpuCore::Arm(s) = &sys.core0 else {
                unreachable!()
            };
            assert_eq!(s.mode(), ExecMode::Thread, "INTE=0 must not dispatch IRQ");
        }
        // Raw INTR bit must be latched even though no NVIC pending was set.
        assert_eq!(
            sys.periph.timer0.read(sys.current_tick, 0x3C) & 0x0F,
            0x01,
            "raw INTR alarm0 should be latched while INTE was 0"
        );
        assert!(
            !sys.nvic0.is_pending(0),
            "INTE=0: NVIC pending must NOT be set"
        );

        // Now enable INTE for alarm0 — INTS becomes 1 immediately, and the
        // very next system step must observe the level-sensitive line and
        // set NVIC pending → take exception entry.
        sys.periph.timer0.write(sys.current_tick, 0x040, 0x01); // INTE = 1
        let mut entered = false;
        for _ in 0..8 {
            assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
            let CpuCore::Arm(s) = &sys.core0 else {
                unreachable!()
            };
            if s.mode() == ExecMode::Handler {
                entered = true;
                assert_eq!(s.pc() & !1, 0x2000_1000, "handler PC");
                break;
            }
        }
        assert!(
            entered,
            "late INTE=1 with raw INTR latched must dispatch IRQ"
        );
    }

    /// Case 2: INTF (force interrupt) with INTE enabled but no alarm armed.
    /// `Timer::step` never returns a fired bit for INTF, so the old
    /// fire-mask-only routing dropped this entirely.
    #[test]
    fn intf_dispatches_irq_without_alarm_fire() {
        let mut sys = Rp2350System::new();
        install_b_dot_loop_and_handler(&mut sys);

        // INTE=1 + INTF=1 on alarm0 → INTS bit0 = 1 with no real alarm.
        sys.periph.timer0.write(Tick(0), 0x040, 0x01); // INTE
        sys.periph.timer0.write(Tick(0), 0x044, 0x01); // INTF (force)
        assert_eq!(
            sys.periph.timer0.read(Tick(0), 0x048) & 0x0F,
            0x01,
            "INTS must reflect (INTR&INTE)|INTF"
        );

        let mut entered = false;
        for _ in 0..8 {
            assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
            let CpuCore::Arm(s) = &sys.core0 else {
                unreachable!()
            };
            if s.mode() == ExecMode::Handler {
                entered = true;
                assert_eq!(s.pc() & !1, 0x2000_1000);
                break;
            }
        }
        assert!(entered, "INTF alone with INTE=1 must dispatch IRQ");
    }

    /// Case 3: All alarms disarmed + INTF set. This pins down that the
    /// post-step settle path is no longer short-circuited by
    /// `has_armed_alarms()`: the level-sensitive INTS must still be sampled
    /// and routed to the NVIC even when no alarm machinery is active.
    #[test]
    fn intf_dispatches_irq_with_all_alarms_disarmed() {
        let mut sys = Rp2350System::new();
        install_b_dot_loop_and_handler(&mut sys);

        // Sanity: no alarms armed.
        assert!(!sys.periph.timer0.has_armed_alarms());
        assert_eq!(sys.periph.timer0.read(Tick(0), 0x20) & 0x0F, 0); // ARMED == 0

        // INTE + INTF on alarm0 only.
        sys.periph.timer0.write(Tick(0), 0x040, 0x01);
        sys.periph.timer0.write(Tick(0), 0x044, 0x01);

        let mut entered = false;
        for _ in 0..8 {
            assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
            let CpuCore::Arm(s) = &sys.core0 else {
                unreachable!()
            };
            if s.mode() == ExecMode::Handler {
                entered = true;
                break;
            }
        }
        assert!(
            entered,
            "INTF must dispatch even with all alarms disarmed (no has_armed_alarms gate)"
        );
    }

    #[test]
    fn primask_keeps_wfe_asleep_until_exception_entry() {
        let mut sys = Rp2350System::new();
        install_b_dot_loop_and_handler(&mut sys);

        let CpuCore::Arm(state) = &mut sys.core0 else {
            unreachable!()
        };
        state.reg.primask = true;
        sys.wfe_sleeping[0] = true;

        // Arm + force TIMER0 alarm0 IRQ — INTE+INTF makes INTS=1 deterministically
        // without having to wait the alarm out.
        sys.periph.timer0.write(Tick(0), 0x040, 0x01);
        sys.periph.timer0.write(Tick(0), 0x044, 0x01);

        assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
        assert!(sys.wfe_sleeping[0]);
        assert!(
            sys.nvic0.is_pending(0),
            "IRQ stays pending while PRIMASK blocks dispatch"
        );
        let CpuCore::Arm(s) = &sys.core0 else {
            unreachable!()
        };
        assert_eq!(
            s.mode(),
            ExecMode::Thread,
            "PRIMASK must block dispatch — still in Thread mode"
        );

        // Clear PRIMASK and step again — dispatch must now fire.
        let CpuCore::Arm(state) = &mut sys.core0 else {
            unreachable!()
        };
        state.reg.primask = false;
        let mut entered = false;
        for _ in 0..4 {
            assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
            let CpuCore::Arm(s) = &sys.core0 else {
                unreachable!()
            };
            if s.mode() == ExecMode::Handler {
                entered = true;
                break;
            }
        }
        assert!(entered, "dispatch must fire once PRIMASK clears");
    }

    // ------------------------------------------------------------------------
    // Major: FIFO RDY rise must wake the *sender* core from WFE.
    //
    // The SDK's `multicore_fifo_push_blocking` writes one word at a time to
    // FIFO_WR, spinning on `RDY` (FIFO_ST bit1 = TX not full) with WFE in
    // between. When the FIFO fills (4 entries) the next push fails and the
    // sender drops into WFE waiting for RDY. The receiver draining one
    // word via FIFO_RD rises RDY on the sender — which must propagate as a
    // wake event. Without this, dual-core firmware that round-trips many
    // messages would hang on the 5th push forever.
    // ------------------------------------------------------------------------

    /// Receiver-side FIFO_RD pop (via the CPU bus path) must wake the
    /// sender core if it is WFE-sleeping. Mirrors RP2040's equivalent in
    /// `handle_inter_core_fifo_write` / drain-side wake.
    #[test]
    fn fifo_drain_wakes_sender_from_wfe() {
        // Build a tiny core1 program that issues `LDR R0, [R1]` where R1
        // points to FIFO_RD — a single instruction drains one slot via the
        // real SystemBus path (not via dispatch_sio_fifo_write_for_test).
        let mut sys = Rp2350System::new();
        // core0 thread: `B .` so its PC is pinned at 0x20000000.
        sys.bus.sram_mut().load(0x2000_0000, &[0xFE, 0xE7]);
        // core1 thread: `LDR R0, [R1]` (T1 16-bit: 0x6808) then `B .`.
        // 0x6808 = LDR R0, [R1, #0]
        sys.bus.sram_mut().load(0x2000_3000, &[0x08, 0x68]); // LDR R0,[R1,#0]
        sys.bus.sram_mut().load(0x2000_3002, &[0xFE, 0xE7]); // B .
        // Core1 vector table entry / launch params.
        sys.bus
            .sram_mut()
            .load(0x2000_2004, &0x2000_3001u32.to_le_bytes());

        // Boot core1 via dispatch helper (drain echoes inline to respect
        // FIFO capacity).
        let CpuCore::Arm(s0) = &mut sys.core0 else {
            unreachable!()
        };
        s0.reg.set_pc(0x2000_0000);
        s0.reg.set_sp_main(0x2008_0000);
        for &w in &[0u32, 0, 1, 0x2000_2000, 0x2007_8000, 0x2000_3001] {
            sys.dispatch_sio_fifo_write_for_test(0, w);
            if sys.periph.sio.fifo.has_rx(0) {
                let _ = sys.periph.sio.read(0, 0x058);
            }
        }
        assert!(sys.core1_is_running());

        // Fill the core0→core1 FIFO to capacity (4 deep). Drain echoes
        // accumulated on core0's RX are already handled above.
        for i in 0..crate::sio::FIFO_CAPACITY as u32 {
            sys.dispatch_sio_fifo_write_for_test(0, 0x1000 + i);
        }
        // Drop core0 into WFE sleep — mirrors `multicore_fifo_push_blocking`
        // observing the 5th push failing and entering WFE on RDY=0.
        sys.wfe_sleeping[0] = true;
        // Sanity: core0→core1 FIFO is full from core0's side.
        assert_eq!(
            sys.periph.sio.fifo.read_st(0) & 0b10,
            0,
            "core0 RDY must be 0"
        );

        // Point core1's R1 at FIFO_RD (its own RX). Stepping core1 issues
        // LDR via SystemBus, which pops one word and must signal core0's
        // event register (= wake).
        let CpuCore::Arm(s1) = &mut sys.core1 else {
            unreachable!()
        };
        s1.reg.r[1] = 0xD000_0058;

        assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
        assert!(
            !sys.wfe_sleeping[0],
            "core0 must wake from WFE when receiver drains FIFO_RD"
        );
        // And core1 actually got the FIFO_RD value (LDR completed).
        let CpuCore::Arm(s1) = &sys.core1 else {
            unreachable!()
        };
        assert_eq!(s1.reg.r[0], 0x1000, "core1 LDR must pop the head word");
    }

    // -----------------------------------------------------------------------

    /// `decode_mmio` must classify each PIO block (base, +0x1000 XOR,
    /// +0x2000 SET, +0x3000 CLR) and must not let PIO addresses leak
    /// through to the `Other` fallback bucket.
    #[test]
    fn decode_mmio_classifies_pio_blocks_and_aliases() {
        for (idx, base) in [(0usize, PIO0_BASE), (1, PIO1_BASE), (2, PIO2_BASE)] {
            // Base block — CTRL @ 0x000.
            assert_eq!(
                decode_mmio(base),
                MmioRegion::Pio {
                    index: idx,
                    offset: 0x000,
                    write_kind: WriteKind::Normal,
                }
            );
            // INTR @ RP2350 offset 0x16C, no alias.
            assert_eq!(
                decode_mmio(base + 0x16C),
                MmioRegion::Pio {
                    index: idx,
                    offset: 0x16C,
                    write_kind: WriteKind::Normal,
                }
            );
            // CTRL via the three atomic aliases.
            for (alias_offset, expected) in [
                (0x1000u32, WriteKind::Xor),
                (0x2000, WriteKind::Set),
                (0x3000, WriteKind::Clr),
            ] {
                assert_eq!(
                    decode_mmio(base + alias_offset),
                    MmioRegion::Pio {
                        index: idx,
                        offset: 0x000,
                        write_kind: expected,
                    },
                    "PIO{idx} alias {alias_offset:#X}"
                );
            }
        }
        // One past the last alias should NOT decode as PIO.
        assert!(!matches!(
            decode_mmio(PIO0_BASE + 0x8000),
            MmioRegion::Pio { .. }
        ));
    }

    /// CTRL, INSTR_MEM[0] and TXF0 round-trip through SystemBus reads
    /// and writes — and writing TXF0 raises the corresponding FLEVEL
    /// counter (proof that the call lands in the actual `PioBlock` and
    /// not a stub).
    #[test]
    fn pio0_ctrl_instr_mem_and_txf_round_trip_via_system_bus() {
        let mut sys = Rp2350System::new();
        let mut effects = BusEffects::default();
        let mut sb = SystemBus {
            bus: &mut sys.bus,
            periph: &mut sys.periph,
            dma: &mut sys.dma,
            monitor: &mut sys.global_monitor,
            tick: Tick(0),
            local: CoreBusBinding {
                arm_privileged: Some(true),
                nvic: &mut sys.nvic0,
                scs: &mut sys.scs0,
                irq_mask: crate::nvic::IrqMask::default(),
                core_id: 0,
            },
            effects: &mut effects,
        };

        // CTRL @ PIO0+0x000: enable SM0+SM2.
        sb.write32(&(), PIO0_BASE /* CTRL */, 0x05).unwrap();
        assert_eq!(sb.read32(&(), PIO0_BASE /* CTRL */).unwrap() & 0xF, 0x05);

        // INSTR_MEM[0] @ PIO0+0x048: write a SET PINS, 1 (0xE001).
        sb.write32(&(), PIO0_BASE + 0x048, 0xE001).unwrap();
        assert_eq!(sb.read32(&(), PIO0_BASE + 0x048).unwrap(), 0xE001);

        // TXF0 @ PIO0+0x010: pushing a word must drop the corresponding
        // FSTAT.TXEMPTY bit and bump FLEVEL[3:0] to 1.
        sb.write32(&(), PIO0_BASE + 0x010, 0xDEAD_BEEF).unwrap();
        let fstat = sb.read32(&(), PIO0_BASE + 0x004).unwrap();
        assert_eq!(fstat & (1 << 24), 0, "FSTAT.TXEMPTY[0] must clear");
        let flevel = sb.read32(&(), PIO0_BASE + 0x00C).unwrap();
        assert_eq!(flevel & 0xF, 1, "FLEVEL TX0 = 1");
    }

    /// PIO0/1/2 must each have their own state — writes to one block
    /// must not leak into another.
    #[test]
    fn pio0_pio1_pio2_are_independent_via_system_bus() {
        let mut sys = Rp2350System::new();
        let mut effects = BusEffects::default();
        let mut sb = SystemBus {
            bus: &mut sys.bus,
            periph: &mut sys.periph,
            dma: &mut sys.dma,
            monitor: &mut sys.global_monitor,
            tick: Tick(0),
            local: CoreBusBinding {
                arm_privileged: Some(true),
                nvic: &mut sys.nvic0,
                scs: &mut sys.scs0,
                irq_mask: crate::nvic::IrqMask::default(),
                core_id: 0,
            },
            effects: &mut effects,
        };

        // Write a distinct INSTR_MEM[0] to each block.
        for (base, val) in [
            (PIO0_BASE, 0xE000u32),
            (PIO1_BASE, 0xE111),
            (PIO2_BASE, 0xE222),
        ] {
            sb.write32(&(), base + 0x048, val).unwrap();
        }
        for (base, val) in [
            (PIO0_BASE, 0xE000u32),
            (PIO1_BASE, 0xE111),
            (PIO2_BASE, 0xE222),
        ] {
            let got = sb.read32(&(), base + 0x048).unwrap();
            assert_eq!(got, val, "PIO @ {base:#X} INSTR_MEM[0] independence");
        }
    }

    /// PIO INTR / IRQ family registers live at the RP2350 offsets
    /// (INTR @ 0x16C, IRQ0_INTE @ 0x170, ...). Writing to the *RP2040*
    /// offsets on an RP2350 PIO block must NOT touch the IRQ registers
    /// — `PioRegMap` gates them off.
    #[test]
    fn pio_intr_family_uses_rp2350_offsets_via_system_bus() {
        let mut sys = Rp2350System::new();
        let mut effects = BusEffects::default();
        let mut sb = SystemBus {
            bus: &mut sys.bus,
            periph: &mut sys.periph,
            dma: &mut sys.dma,
            monitor: &mut sys.global_monitor,
            tick: Tick(0),
            local: CoreBusBinding {
                arm_privileged: Some(true),
                nvic: &mut sys.nvic0,
                scs: &mut sys.scs0,
                irq_mask: crate::nvic::IrqMask::default(),
                core_id: 0,
            },
            effects: &mut effects,
        };

        // IRQ0_INTE @ RP2350 offset 0x170.
        sb.write32(&(), PIO0_BASE + 0x170, 0x00F).unwrap();
        assert_eq!(sb.read32(&(), PIO0_BASE + 0x170).unwrap(), 0x00F);

        // Writing to the RP2040 IRQ0_INTE offset (0x12C) must NOT
        // touch the IRQ register — it falls through the unmapped
        // bucket. Read-back at 0x170 must still be 0x00F.
        sb.write32(&(), PIO0_BASE + 0x12C, 0x0F0).unwrap();
        assert_eq!(
            sb.read32(&(), PIO0_BASE + 0x170).unwrap(),
            0x00F,
            "RP2040 INTE offset must NOT alias to RP2350 INTE"
        );
    }

    /// The reset FIFO mode hides random storage. GPIOBASE bit 4 is writable.
    #[test]
    fn rp2350_default_putget_is_hidden_and_gpiobase_is_writable() {
        let mut sys = Rp2350System::new();
        let mut effects = BusEffects::default();
        let mut sb = SystemBus {
            bus: &mut sys.bus,
            periph: &mut sys.periph,
            dma: &mut sys.dma,
            monitor: &mut sys.global_monitor,
            tick: Tick(0),
            local: CoreBusBinding {
                arm_privileged: Some(true),
                nvic: &mut sys.nvic0,
                scs: &mut sys.scs0,
                irq_mask: crate::nvic::IrqMask::default(),
                core_id: 0,
            },
            effects: &mut effects,
        };

        // RXFx_PUTGETy window: pick four offsets across the 0x128..0x164
        // range. Writes do not fault; reads return 0.
        for off in [0x128_u32, 0x140, 0x150, 0x164] {
            sb.write32(&(), PIO0_BASE + off, 0xDEAD_BEEF).unwrap();
            assert_eq!(
                sb.read32(&(), PIO0_BASE + off).unwrap(),
                0,
                "PUTGET word at +{off:#X} must read zero in normal FIFO mode"
            );
        }
        sb.write32(&(), PIO0_BASE + 0x168, 16).unwrap();
        assert_eq!(sb.read32(&(), PIO0_BASE + 0x168).unwrap(), 16);
    }

    /// CTRL writes via the SET alias (`base + 0x2000`) must OR into the
    /// existing CTRL value — proves the atomic-alias path reaches the
    /// PIO write_reg with WriteKind::Set.
    #[test]
    fn pio_ctrl_set_alias_via_system_bus() {
        let mut sys = Rp2350System::new();
        let mut effects = BusEffects::default();
        let mut sb = SystemBus {
            bus: &mut sys.bus,
            periph: &mut sys.periph,
            dma: &mut sys.dma,
            monitor: &mut sys.global_monitor,
            tick: Tick(0),
            local: CoreBusBinding {
                arm_privileged: Some(true),
                nvic: &mut sys.nvic0,
                scs: &mut sys.scs0,
                irq_mask: crate::nvic::IrqMask::default(),
                core_id: 0,
            },
            effects: &mut effects,
        };

        // Normal CTRL write enables SM0 only.
        sb.write32(&(), PIO0_BASE /* CTRL */, 0x01).unwrap();
        assert_eq!(sb.read32(&(), PIO0_BASE /* CTRL */).unwrap() & 0xF, 0x01);

        // SET alias adds SM2.
        sb.write32(&(), PIO0_BASE + 0x2000, 0x04).unwrap();
        assert_eq!(
            sb.read32(&(), PIO0_BASE /* CTRL */).unwrap() & 0xF,
            0x05,
            "SET alias must OR into CTRL"
        );

        // CLR alias removes SM0.
        sb.write32(&(), PIO0_BASE + 0x3000, 0x01).unwrap();
        assert_eq!(
            sb.read32(&(), PIO0_BASE /* CTRL */).unwrap() & 0xF,
            0x04,
            "CLR alias must clear CTRL bits"
        );
    }

    #[test]
    fn step_one_succeeds_with_pio_mounted() {
        let mut sys = Rp2350System::new();
        // No firmware loaded: core0 will fetch from address 0 (ROM
        // stub at 0 in the memory map). Whatever it does, the step
        // call shape — and especially the borrow split that now hands
        // out three PIO blocks — must compile and run without
        // panicking the bus.
        let _ = sys.step_one();
    }

    // -----------------------------------------------------------------------
    // PIO P1: state-machine execution from step_one + FUNCSEL
    // routing into resolved_gpio.
    //
    // These tests exercise the full integration path:
    //   set_ctrl → next_due → step_one → step → resolve_gpio
    // and pin a FUNCSEL=PIO0/1/2 IO_BANK0 write to a specific pad bit in
    // `resolved_gpio`. They explicitly do NOT use direct `block.step()`
    // calls; the assertion is that `Rp2350System::step_one` is the one
    // driving the SMs.
    // -----------------------------------------------------------------------

    /// Park core0 on `B .` at 0x2000_0000 so that each `step_one()` makes
    /// exactly one tick of progress without doing any bus traffic of its
    /// own — leaves PIO as the sole source of GPIO change. Reuses the
    /// idle-loop helper already used by the DMA E2E tests.
    fn park_core0_b_dot(sys: &mut Rp2350System) {
        sys.bus.sram_mut().load(0x2000_0000, &[0xFE, 0xE7]); // B .
        let CpuCore::Arm(state) = &mut sys.core0 else {
            unreachable!();
        };
        state.reg.set_pc(0x2000_0000);
        state.reg.set_sp_main(0x2008_0000);
        state.reg.set_lr(0xDEAD_BEEF);
    }

    /// Set IO_BANK0 GPIOx_CTRL.FUNCSEL for `pin` (lo bank, GPIO0-31).
    fn set_funcsel(sys: &mut Rp2350System, pin: u32, funcsel: u8) {
        enable_pads(sys, &[pin]);
        sys.periph
            .io_bank0
            .write(IO_BANK0_BASE + 0x004 + pin * 8, funcsel as u32);
    }

    /// Configure SM0 of `block` to run a tight `SET PINS, <data>` /
    /// `JMP 0` loop driving `set_count` consecutive pins starting at
    /// `set_base`. Default clkdiv is 1 (period_ticks=1), so each tick
    /// advances one instruction.
    fn arm_pio_set_pins_loop(
        block: &mut PioBlock,
        set_base: u8,
        set_count: u8,
        data: u8,
        tick: Tick,
    ) {
        // SET PINS, <data> (no side-set, no delay):
        // opcode=111, delay/sideset=00000, dst=000 (PINS), data=<data>
        let set_pins = 0xE000u16 | ((data as u16) & 0x1F);
        block.instr_mem[0] = set_pins;
        block.instr_mem[1] = 0x0000; // JMP 0 (always)
        block.sm_config[0].set_base = set_base;
        block.sm_config[0].set_count = set_count;
        block.set_ctrl(0x1, tick); // SM0 enable
    }

    /// PIO0 SET PINS,1 drives `resolved_gpio` bit 0 high when
    /// FUNCSEL=PIO0 is selected for GPIO0 — the headline P1 integration
    /// test.
    #[test]
    fn pio0_set_pins_drives_resolved_gpio_via_step_one() {
        let mut sys = Rp2350System::new();
        park_core0_b_dot(&mut sys);

        // First arm PINDIRS, then SET PINS. Two-instruction prologue at
        // addresses 0 (SET PINDIRS,1) and 1 (SET PINS,1), then loop.
        // SET PINDIRS, 1: opcode=111, dst=100 (pindirs), data=00001 → 0xE081.
        sys.periph.pio0.instr_mem[0] = 0xE081;
        sys.periph.pio0.instr_mem[1] = 0xE001;
        sys.periph.pio0.instr_mem[2] = 0x0001; // JMP 1 (loops on SET PINS,1)
        sys.periph.pio0.sm_config[0].set_base = 0;
        sys.periph.pio0.sm_config[0].set_count = 1;
        sys.periph.pio0.set_ctrl(0x1, Tick(0)); // SM0 enable; next_due → Tick(1)

        // GPIO0 → FUNCSEL=PIO0.
        set_funcsel(&mut sys, 0, FUNCSEL_PIO0);

        // Step a few ticks: tick 1 = SET PINDIRS,1, tick 2 = SET PINS,1.
        for _ in 0..4 {
            assert!(sys.step_one(), "step_one must not halt while parked on B .");
        }

        assert_ne!(
            sys.resolved_gpio.out() & 1,
            0,
            "GPIO0 must be driven high by PIO0 SET PINS,1"
        );
        assert_ne!(
            sys.resolved_gpio.oe() & 1,
            0,
            "GPIO0 OE must be set by PIO0 SET PINDIRS,1"
        );
    }

    /// FUNCSEL=SIO on the same pin must isolate PIO0's output —
    /// `resolved_gpio` bit 0 must stay low even when PIO0 is driving its
    /// own gpio_out high. Proves the FUNCSEL branch in `resolve_gpio`
    /// actually gates and is not an OR-merge.
    #[test]
    fn pio_output_gated_by_funcsel_sio() {
        let mut sys = Rp2350System::new();
        park_core0_b_dot(&mut sys);

        sys.periph.pio0.instr_mem[0] = 0xE081; // SET PINDIRS,1
        sys.periph.pio0.instr_mem[1] = 0xE001; // SET PINS,1
        sys.periph.pio0.instr_mem[2] = 0x0001; // JMP 1
        sys.periph.pio0.sm_config[0].set_base = 0;
        sys.periph.pio0.sm_config[0].set_count = 1;
        sys.periph.pio0.set_ctrl(0x1, Tick(0));

        // Leave GPIO0 at FUNCSEL=SIO (the reset value here, after the
        // explicit write — *not* the default 0x1F NULL which would also
        // gate the pad).
        set_funcsel(&mut sys, 0, FUNCSEL_SIO);

        for _ in 0..4 {
            assert!(sys.step_one());
        }

        // PIO0 itself must have driven its internal gpio_out bit (proves
        // the SM did execute), but FUNCSEL gating must keep the pad low.
        assert_ne!(
            sys.periph.pio0.gpio_out() & 1,
            0,
            "PIO0 SM must have driven its internal gpio_out (sanity)"
        );
        assert_eq!(
            sys.resolved_gpio.out() & 1,
            0,
            "FUNCSEL=SIO must gate PIO0 output from reaching the pad"
        );
    }

    /// PIO0/1/2 are independent: PIO1 with FUNCSEL=PIO1 on GPIO10 must
    /// drive GPIO10 without touching GPIO0 (FUNCSEL=PIO0). Catches any
    /// accidental aliasing in the borrow-split or the resolve_gpio
    /// match arms.
    #[test]
    fn pio0_pio1_pio2_resolve_to_independent_pins() {
        let mut sys = Rp2350System::new();
        park_core0_b_dot(&mut sys);

        // PIO0 → GPIO0
        arm_pio_set_pins_loop(
            &mut sys.periph.pio0,
            /*set_base=*/ 0,
            /*count=*/ 1,
            /*data=*/ 1,
            Tick(0),
        );
        sys.periph.pio0.instr_mem[0] = 0xE081; // SET PINDIRS,1 → enable pin 0 OE
        sys.periph.pio0.instr_mem[1] = 0xE001; // SET PINS,1
        sys.periph.pio0.instr_mem[2] = 0x0001; // loop on idx 1
        set_funcsel(&mut sys, 0, FUNCSEL_PIO0);

        // PIO1 → GPIO10
        arm_pio_set_pins_loop(
            &mut sys.periph.pio1,
            /*set_base=*/ 10,
            /*count=*/ 1,
            1,
            Tick(0),
        );
        sys.periph.pio1.instr_mem[0] = 0xE081;
        sys.periph.pio1.instr_mem[1] = 0xE001;
        sys.periph.pio1.instr_mem[2] = 0x0001;
        set_funcsel(&mut sys, 10, FUNCSEL_PIO1);

        // PIO2 → GPIO20
        arm_pio_set_pins_loop(
            &mut sys.periph.pio2,
            /*set_base=*/ 20,
            /*count=*/ 1,
            1,
            Tick(0),
        );
        sys.periph.pio2.instr_mem[0] = 0xE081;
        sys.periph.pio2.instr_mem[1] = 0xE001;
        sys.periph.pio2.instr_mem[2] = 0x0001;
        set_funcsel(&mut sys, 20, FUNCSEL_PIO2);

        for _ in 0..4 {
            assert!(sys.step_one());
        }

        let out = sys.resolved_gpio.out();
        assert_ne!(out & (1 << 0), 0, "PIO0 must drive GPIO0");
        assert_ne!(out & (1 << 10), 0, "PIO1 must drive GPIO10");
        assert_ne!(out & (1 << 20), 0, "PIO2 must drive GPIO20");
        // No leakage to neighbouring pins.
        assert_eq!(
            out & !((1 << 0) | (1 << 10) | (1 << 20)),
            0,
            "no other pin must be driven"
        );
    }

    /// Side-set drives an additional pin in the same instruction. Set
    /// PIO0 SM0 with sideset_count=1, sideset_base=5; execute
    /// `SET PINS, 1  side 1`. After PINDIRS prologues for both GPIO0
    /// and GPIO5, both pads must go high in the same tick.
    #[test]
    fn pio0_side_set_drives_additional_pin() {
        use mimop_rp_common::pio::instruction::SideSetConfig;

        let mut sys = Rp2350System::new();
        park_core0_b_dot(&mut sys);

        // Configure side-set: 1 bit non-optional on pin 5.
        sys.periph.pio0.sm_config[0].side_set = SideSetConfig {
            count: 1,
            optional: false,
        };
        sys.periph.pio0.sm_config[0].sideset_base = 5;
        // Mirror to the *_hw fields (PINCTRL.SIDESET_COUNT readback path).
        sys.periph.pio0.sideset_count_hw[0] = 1;
        sys.periph.pio0.side_en_hw[0] = false;

        sys.periph.pio0.sm_config[0].set_base = 0;
        sys.periph.pio0.sm_config[0].set_count = 1;

        // Program (no side-set on the prologue PINDIRS — we just need OE
        // up. Side-set encoding only affects SET PINS,1 at idx 2).
        //
        // Encoding of SET PINS,1 with side=1, delay=0, sideset_count=1
        // non-optional:
        //   delay_bits = 5 - 1 = 4
        //   ds_field   = (ss << 4) | delay = (1 << 4) | 0 = 0x10
        //   raw        = 0xE000 | (0x10 << 8) | (000 << 5) | 0x01
        //              = 0xE000 | 0x1000 | 0x01 = 0xF001
        //
        // PINDIRS for pin 5: temporarily reconfigure set_base/count via
        // two passes is unwieldy — instead use a wider PINDIRS write
        // that covers both pins. SET PINDIRS, 0b00011 (data=3) with
        // set_base=0, set_count=6 lights OE for pins 0 and 5. But here
        // set_count=1 is already wired; simplest is two separate
        // PINDIRS via PIO_SM_INSTR forced exec, or reconfigure set_base
        // per instruction. Cleanest: hand-set OE manually before the
        // loop (this isolates the side-set semantics).
        // No: that bypasses what we're testing. Use SET PINDIRS with a
        // run of bits and a temporarily widened set_base/set_count for
        // the PINDIRS phase: program addr 0 = SET PINDIRS,1 (pin 0,
        // count 1), addr 1 = SET PINDIRS,1 (pin 5, count 1) — but
        // SmConfig only carries one set_base. So drive OE directly via
        // `pio0.gpio_oe`-style setter? `commit_gpio` is private.
        //
        // Simplest robust path: pre-enable OE by forcing two SET PINDIRS
        // instructions via SMx_INSTR (the forced-exec path bypasses the
        // FIFO/PC), one for each pin, while temporarily flipping
        // set_base. This still goes through `commit_gpio` so we exercise
        // the same OE accounting the SM would.
        // Easier still: configure set_count=6 covering pins 0..5 and use
        // SET PINDIRS, 0b100001 (=33, but data is only 5 bits ⇒ 0b00001
        // wraps). Pins 0..5 with count=6 and data=0b100001 isn't
        // expressible — SET data is 5 bits.
        //
        // Use the manual gpio_oe pre-poke via a public helper: there is
        // none. Fall back to two pre-loop SM_INSTR pokes (forced exec).
        // SET PINDIRS,1 with set_base=0 then set_base=5.
        sys.periph.pio0.instr_mem[0] = 0xF001; // SET PINS,1 side 1 (drives pin 0 + pin 5)
        sys.periph.pio0.instr_mem[1] = 0x0000; // JMP 0 (loop)

        // Pre-loop: force-exec SET PINDIRS,1 for pin 0 then pin 5 by
        // flipping set_base across two forced executions. The forced
        // instruction is written through `pio0.write_reg` to the
        // SM0_INSTR register so it takes the same OE accounting path.
        // SM0_INSTR offset = SM_BASE (0xC8) + SM_INSTR (0x10) = 0xD8.
        sys.periph.pio0.sm_config[0].set_base = 0;
        sys.periph.pio0.write_reg(
            0xD8,
            0xE081, // SET PINDIRS,1
            WriteKind::Normal,
            Tick(0),
        );
        sys.periph.pio0.sm_config[0].set_base = 5;
        sys.periph
            .pio0
            .write_reg(0xD8, 0xE081, WriteKind::Normal, Tick(0));
        // Restore set_base for the SM loop (drives pin 0).
        sys.periph.pio0.sm_config[0].set_base = 0;

        sys.periph.pio0.set_ctrl(0x1, Tick(0));

        set_funcsel(&mut sys, 0, FUNCSEL_PIO0);
        set_funcsel(&mut sys, 5, FUNCSEL_PIO0);

        for _ in 0..3 {
            assert!(sys.step_one());
        }

        let out = sys.resolved_gpio.out();
        assert_ne!(
            out & (1 << 0),
            0,
            "SET PINS,1 must drive GPIO0 (main destination)"
        );
        assert_ne!(
            out & (1 << 5),
            0,
            "side-set must drive GPIO5 in the same tick"
        );
    }

    /// Idle PIO: a freshly-constructed `Rp2350System` whose PIO blocks
    /// have no SM enabled must report `next_due() == None` on all three
    /// blocks, so the `step_one` PIO guards short-circuit (zero-cost
    /// hot path). Indirect proof: after many ticks the resolved_gpio
    /// stays at its post-reset value (all zeros) when no PIO is armed.
    #[test]
    fn idle_pio_next_due_is_none_and_resolved_gpio_quiet() {
        let mut sys = Rp2350System::new();
        park_core0_b_dot(&mut sys);

        assert_eq!(sys.periph.pio0.next_due(), None);
        assert_eq!(sys.periph.pio1.next_due(), None);
        assert_eq!(sys.periph.pio2.next_due(), None);

        for _ in 0..16 {
            assert!(sys.step_one());
        }

        // PIO never fired → no FUNCSEL=PIO* on any pin → resolved_gpio
        // mirrors only the (zero) SIO state.
        assert_eq!(sys.resolved_gpio.out(), 0);
        assert_eq!(sys.resolved_gpio.oe(), 0);
        // PIO blocks remained idle.
        assert_eq!(sys.periph.pio0.next_due(), None);
        assert_eq!(sys.periph.pio1.next_due(), None);
        assert_eq!(sys.periph.pio2.next_due(), None);
    }

    // -----------------------------------------------------------------------
    // PIO P2: FIFO + IN/OUT/PUSH/PULL + DMA DREQ integration
    //
    // P2 wires three things end-to-end:
    //   (a) CPU MMIO write → TXFx → SM PULL+OUT → resolved_gpio
    //   (b) DMA channel mem→TXFx paced by `DREQ_PIOn_TX_SMx` → FIFO level moves
    //   (c) DMA → TXFx → SM PULL+OUT → resolved_gpio (headline P2 E2E)
    // plus liveness/regression tests around DREQ index assignment, FIFO-full
    // stalls, and the subsystem order reversal.
    // -----------------------------------------------------------------------

    /// Encode `SET PINDIRS, data` (no side-set, no delay).
    /// opcode=0xE000, destination=Pindirs(4), data (5 bits).
    fn pio_set_pindirs(data: u8) -> u16 {
        0xE000 | ((4u16) << 5) | ((data as u16) & 0x1F)
    }

    /// Encode `PULL block` (no IfE, BLOCK=1). opcode=0x8000 (Push/Pull),
    /// bit7=1 → PULL, bit5=1 → BLOCK.
    fn pio_pull_block() -> u16 {
        0x8000 | (1 << 7) | (1 << 5)
    }

    /// Encode `OUT PINS, count` (no side-set, no delay). opcode=0x6000,
    /// destination=Pins(0). `count` is 5-bit (32 encoded as 0).
    fn pio_out_pins(count: u8) -> u16 {
        let c = if count == 32 { 0 } else { count & 0x1F };
        // destination = Pins(0) → upper bits of operand byte are 0; only
        // bit-count contributes.
        0x6000 | (c as u16)
    }

    /// Encode `JMP <addr>` (always, no side-set/delay).
    fn pio_jmp(addr: u8) -> u16 {
        // opcode = 0x0000, condition = Always (0).
        addr as u16 & 0x1F
    }

    /// Load a "PULL+OUT loop" into `block` SM0: SET PINDIRS,1 once, then
    /// loop `PULL block ; OUT PINS,1 ; JMP 1`. After this returns, the SM
    /// is enabled and will stall on PULL until something fills TXF0.
    /// `pin` is wired by the caller via `set_funcsel(.., FUNCSEL_PIOn)`.
    fn arm_pio_pull_out_loop_sm0(block: &mut PioBlock, pin: u8) {
        block.instr_mem[0] = pio_set_pindirs(1);
        block.instr_mem[1] = pio_pull_block();
        block.instr_mem[2] = pio_out_pins(1);
        block.instr_mem[3] = pio_jmp(1);
        block.sm_config[0].set_base = pin;
        block.sm_config[0].set_count = 1;
        block.sm_config[0].out_base = pin;
        block.sm_config[0].out_count = 1;
        // Explicit defaults — autopull off so PULL is the only path.
        block.sm_config[0].autopull = false;
        block.sm_config[0].out_shift_right = true;
        block.sm_config[0].pull_threshold = 32;
        block.set_ctrl(0x1, Tick(0)); // SM0 enable
    }

    /// (a) CPU TXF E2E: a CPU MMIO write to `PIO0_TXF0` reaches the SM,
    /// which `PULL`s the word and `OUT PINS, 1` drives `resolved_gpio[0]`.
    /// Proves the full CPU-side path is wired:
    /// CPU `STR` → `SystemBus` → `pio0.write_reg(TXF0)` → FIFO → `exec_pull`
    /// → `exec_out` → `gpio_out` → `resolve_gpio` → `resolved_gpio`.
    #[test]
    fn pio0_cpu_txf_pull_out_drives_resolved_gpio_via_step_one() {
        let mut sys = Rp2350System::new();
        park_core0_b_dot(&mut sys);

        arm_pio_pull_out_loop_sm0(&mut sys.periph.pio0, /*pin=*/ 0);
        set_funcsel(&mut sys, 0, FUNCSEL_PIO0);

        // Step a few ticks. With TXF empty the SM stalls on PULL after the
        // PINDIRS prologue — `resolved_gpio[0]` must stay LOW.
        for _ in 0..8 {
            assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
        }
        assert_eq!(
            sys.resolved_gpio.out() & 1,
            0,
            "SM must stall on empty PULL; pin 0 stays low"
        );
        assert_ne!(
            sys.resolved_gpio.oe() & 1,
            0,
            "SET PINDIRS,1 must have completed once before PULL stalls"
        );

        // CPU writes 1 to TXF0 → PULL unblocks, OUT PINS,1 drives pin 0 high.
        sysbus_write32(&mut sys, PIO0_BASE + PIO_TXF0, 1);
        for _ in 0..6 {
            assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
        }
        assert_ne!(
            sys.resolved_gpio.out() & 1,
            0,
            "CPU TXF write must drive pin 0 high via PULL+OUT"
        );

        // CPU writes 0 to TXF0 → OUT PINS,0 drives pin 0 low (no toggle of OE).
        sysbus_write32(&mut sys, PIO0_BASE + PIO_TXF0, 0);
        for _ in 0..8 {
            assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
        }
        assert_eq!(
            sys.resolved_gpio.out() & 1,
            0,
            "CPU TXF write of 0 must drive pin 0 low"
        );
    }

    /// `assemble_dreq` must place PIO TX/RX bits at the SoC-local indices
    /// 0..23 (PIO0_TX 0..3, PIO0_RX 4..7, PIO1_TX 8..11, PIO1_RX 12..15,
    /// PIO2_TX 16..19, PIO2_RX 20..23). Without any FIFO push, all four TX
    /// bits per block must be set (TX FIFO has space at reset) and all four
    /// RX bits must be clear (RX FIFO empty at reset). UART bits stay where
    /// they were (28..31).
    #[test]
    fn assemble_dreq_pio_indices_match_p2_layout() {
        let sys = Rp2350System::new();
        let dreq = sys.assemble_dreq();
        // PIO0/1/2 TX SMs: all 4 SMs have FIFO space → bits 0..3, 8..11, 16..19 set.
        for sm in 0..4u8 {
            assert_ne!(
                dreq & (1u64 << (DREQ_PIO0_TX_SM0 + sm)),
                0,
                "PIO0_TX_SM{sm} must be set at reset"
            );
            assert_ne!(
                dreq & (1u64 << (DREQ_PIO1_TX_SM0 + sm)),
                0,
                "PIO1_TX_SM{sm} must be set at reset"
            );
            assert_ne!(
                dreq & (1u64 << (DREQ_PIO2_TX_SM0 + sm)),
                0,
                "PIO2_TX_SM{sm} must be set at reset"
            );
            // RX FIFOs empty → bits 4..7, 12..15, 20..23 clear.
            assert_eq!(
                dreq & (1u64 << (DREQ_PIO0_RX_SM0 + sm)),
                0,
                "PIO0_RX_SM{sm} must be clear at reset"
            );
            assert_eq!(
                dreq & (1u64 << (DREQ_PIO1_RX_SM0 + sm)),
                0,
                "PIO1_RX_SM{sm} must be clear at reset"
            );
            assert_eq!(
                dreq & (1u64 << (DREQ_PIO2_RX_SM0 + sm)),
                0,
                "PIO2_RX_SM{sm} must be clear at reset"
            );
        }
        // UART DMA is disabled at reset.
        assert_eq!(dreq & (1u64 << DREQ_UART0_TX), 0);
        assert_eq!(dreq & (1u64 << DREQ_UART1_TX), 0);
        assert_eq!(
            dreq >> 32,
            (1u64 << (DREQ_HSTX - 32)) | (1u64 << (DREQ_XIP_QMITX - 32))
        );
    }

    /// Filling PIO0 SM0 TX FIFO must drop bit 0 of `assemble_dreq`. PIO0
    /// SM1..3 stay asserted because their FIFOs are still empty.
    #[test]
    fn assemble_dreq_pio0_tx_deasserts_when_fifo_full() {
        let mut sys = Rp2350System::new();
        // Default TX FIFO depth is 4 — push 4 words via the SM-level FIFO.
        for _ in 0..4 {
            assert!(sys.periph.pio0.fifo[0].tx_push(0xDEAD_BEEF));
        }
        assert!(sys.periph.pio0.fifo[0].tx_full());

        let dreq = sys.assemble_dreq();
        assert_eq!(
            dreq & (1u64 << DREQ_PIO0_TX_SM0),
            0,
            "PIO0_TX_SM0 must deassert when TX FIFO is full"
        );
        // Neighboring SMs unaffected.
        assert_ne!(dreq & (1u64 << (DREQ_PIO0_TX_SM0 + 1)), 0);
        assert_ne!(dreq & (1u64 << (DREQ_PIO0_TX_SM0 + 2)), 0);
        assert_ne!(dreq & (1u64 << (DREQ_PIO0_TX_SM0 + 3)), 0);
    }

    /// Pushing into the PIO0 SM0 RX FIFO must assert bit 4 (`PIO0_RX_SM0`).
    #[test]
    fn assemble_dreq_pio0_rx_asserts_when_fifo_has_data() {
        let mut sys = Rp2350System::new();
        assert!(sys.periph.pio0.fifo[0].rx_push(0x1234_5678));
        let dreq = sys.assemble_dreq();
        assert_ne!(
            dreq & (1u64 << DREQ_PIO0_RX_SM0),
            0,
            "PIO0_RX_SM0 must assert when RX FIFO has data"
        );
    }

    /// (b) DMA DREQ pacing: a `mem→PIO0_TXF0` channel paced by
    /// `DREQ_PIO0_TX_SM0` pushes one word per tick until the consumer SM
    /// can keep up; the TXF level + DMA `TRANS_COUNT` advance in lock-step.
    /// This isolates the DMA→TXF wiring from the SM execution side: with
    /// no SM enabled, the channel fills the 4-deep TX FIFO and then parks.
    #[test]
    fn dma_mem_to_pio0_txf_paced_by_dreq_pushes_until_fifo_full() {
        let mut sys = Rp2350System::new();
        install_idle_b_dot_loop(&mut sys);

        // Source = 8 words; PIO0 SM0 is NOT enabled, so only the FIFO
        // depth (4) limits how many transfers complete before the channel
        // parks.
        const FIFO_DEPTH: u32 = 4;
        const COUNT: u32 = 8;
        let src_addr = 0x2000_3000u32;
        let pattern: [u32; COUNT as usize] = [
            0x1111_1111,
            0x2222_2222,
            0x3333_3333,
            0x4444_4444,
            0x5555_5555,
            0x6666_6666,
            0x7777_7777,
            0x8888_8888,
        ];
        for (i, w) in pattern.iter().enumerate() {
            sys.bus
                .sram_mut()
                .load(src_addr + (i as u32) * 4, &w.to_le_bytes());
        }

        program_ch0_m2m(
            &mut sys,
            src_addr,
            PIO0_BASE + PIO_TXF0,
            COUNT,
            CTRL_EN | CTRL_DATA_SIZE_WORD | CTRL_INCR_READ | ctrl_treq(DREQ_PIO0_TX_SM0),
        );

        // Run well past COUNT — without an SM consumer the FIFO fills at 4.
        for _ in 0..(COUNT as usize * 4) {
            assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
        }

        assert!(
            sys.dma.has_active_channels(),
            "channel must park while TXF is full (no consumer)"
        );
        assert_eq!(
            sys.dma.read_reg(CH_TRANS_COUNT),
            COUNT - FIFO_DEPTH,
            "exactly FIFO_DEPTH units may run before DREQ deasserts"
        );
        assert_eq!(
            sys.dma.read_reg(CH_READ_ADDR),
            src_addr + FIFO_DEPTH * 4,
            "read pointer advances by FIFO_DEPTH * 4 bytes"
        );
        assert!(
            sys.periph.pio0.fifo[0].tx_full(),
            "PIO0 SM0 TX FIFO must be full"
        );
        // The first 4 words landed in the TXF in order.
        for (i, want) in pattern[..FIFO_DEPTH as usize].iter().enumerate() {
            let got = sys.periph.pio0.fifo[0]
                .tx_pop()
                .unwrap_or_else(|| panic!("TXF entry {i} missing"));
            assert_eq!(got, *want, "TXF entry {i}");
        }
    }

    /// (c) **Integrated E2E (P2 headline)**: SRAM `[0, 1, 0, 1]` → DMA
    /// (paced by `DREQ_PIO0_TX_SM0`) → PIO0 TXF0 → SM0 `PULL`/`OUT PINS,1`
    /// → `resolved_gpio[0]`. Every source word must be observed on the pad
    /// in order before the channel completes.
    #[test]
    fn dma_to_pio0_to_resolved_gpio_full_chain_p2_headline() {
        let mut sys = Rp2350System::new();
        install_idle_b_dot_loop(&mut sys);

        // 1) Configure PIO0 SM0 with PULL+OUT loop on GPIO0.
        arm_pio_pull_out_loop_sm0(&mut sys.periph.pio0, /*pin=*/ 0);
        set_funcsel(&mut sys, 0, FUNCSEL_PIO0);

        // 2) Source pattern in SRAM. Word-sized so OUT PINS,1 uses bit 0.
        let pattern: [u32; 4] = [0, 1, 0, 1];
        let src_addr = 0x2000_3000u32;
        for (i, w) in pattern.iter().enumerate() {
            sys.bus
                .sram_mut()
                .load(src_addr + (i as u32) * 4, &w.to_le_bytes());
        }

        // 3) Program DMA channel 0 mem→PIO0_TXF0 paced by PIO0_TX_SM0.
        program_ch0_m2m(
            &mut sys,
            src_addr,
            PIO0_BASE + PIO_TXF0,
            pattern.len() as u32,
            CTRL_EN | CTRL_DATA_SIZE_WORD | CTRL_INCR_READ | ctrl_treq(DREQ_PIO0_TX_SM0),
        );

        // 4) Step long enough to drain the pattern; capture per-tick pin0
        //    history. Bound iterations strictly — TX FIFO depth (4) plus
        //    the per-instruction stride (3 instr: PULL, OUT, JMP) means
        //    one word = ~3 ticks of SM work, so 64 is a comfortable cap.
        let mut history = Vec::with_capacity(128);
        for _ in 0..128 {
            assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
            history.push(sys.resolved_gpio.out() & 1);
            // Early exit once *both* the DMA has completed and the SM
            // has consumed every word it queued — the latter requires
            // the TX FIFO to be empty AND the OSR to be re-stalled on
            // PULL (osr_shift_count back at the threshold). Easiest
            // sufficient proxy: channel inactive AND TXF empty AND we've
            // already seen at least 4 transitions in the recorded
            // history (one per source word).
            let transitions_so_far = history.windows(2).filter(|w| w[0] != w[1]).count();
            if !sys.dma.has_active_channels()
                && sys.periph.pio0.fifo[0].tx_empty()
                && transitions_so_far >= 4
            {
                break;
            }
        }

        assert!(
            !sys.dma.has_active_channels(),
            "DMA must complete within the tick budget"
        );

        // Verify the *sequence* of pin transitions: a 0→1→0→1 pattern must
        // appear in order. Coalesce consecutive identical samples first
        // (the SM holds each value for a few ticks), then check the
        // ordered prefix.
        let mut transitions: Vec<u32> = Vec::new();
        for &lvl in &history {
            if transitions.last().copied() != Some(lvl) {
                transitions.push(lvl);
            }
        }
        // First transition is the initial rise from reset (0). Drop the
        // leading 0 if present so the remaining sequence is just rises and
        // falls — we expect the four observed source words to manifest as
        // some prefix of [0,1,0,1] within `transitions`.
        // Smart-friend P: assert *containment in order*, not exact equality,
        // because the pre-loop SET PINDIRS phase + PULL stall may insert a
        // few quiet ticks at level 0 before the first data word lands.
        let expected: [u32; 4] = [0, 1, 0, 1];
        let mut want_idx = 0;
        for &t in &transitions {
            if want_idx < expected.len() && t == expected[want_idx] {
                want_idx += 1;
            }
        }
        assert_eq!(
            want_idx,
            expected.len(),
            "pin 0 history must contain the source pattern 0,1,0,1 in order; \
             saw transitions={transitions:?}"
        );
        // Final settled level matches the last source word (1).
        assert_eq!(
            sys.resolved_gpio.out() & 1,
            1,
            "post-completion pin 0 must reflect last source word (1)"
        );
        assert_eq!(
            sys.dma.read_reg(CH_READ_ADDR),
            src_addr + (pattern.len() as u32) * 4
        );
    }

    /// Regression: the RP2040 UART DREQ numbers (20..23) overlap with
    /// RP2350's PIO2_RX SM0..3 range. A channel programmed with one of
    /// those indices must therefore be paced by **PIO2 RX FIFO** state,
    /// NOT by UART FIFO state. Verifies the new DREQ table assignment.
    #[test]
    fn dma_rp2040_uart_dreq_indices_now_track_pio2_rx_on_rp2350() {
        // PIO2 RX SM0 = DREQ index 20 (same as old RP2040 UART0_TX).
        // With PIO2 RX FIFO empty and PIO2 not running, the channel must
        // never make progress — even though UART0 TX is wide open.
        let mut sys = Rp2350System::new();
        install_idle_b_dot_loop(&mut sys);

        let dst_addr = 0x2000_4000u32;
        sys.bus.sram_mut().load(dst_addr, &[0xAB, 0xAB, 0xAB, 0xAB]);

        // Synthesize a UART0_DR→mem channel paced by index 20 (which on
        // RP2350 is PIO2 RX SM0, NOT UART0 TX). Since PIO2 RX is empty
        // and PIO2 SM0 is idle, this must park indefinitely.
        program_ch0_m2m(
            &mut sys,
            UART0_BASE,
            dst_addr,
            4,
            CTRL_EN | CTRL_DATA_SIZE_BYTE | CTRL_INCR_WRITE | ctrl_treq(20),
        );
        for _ in 0..16 {
            assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
        }
        assert!(
            sys.dma.has_active_channels(),
            "TREQ=20 (PIO2_RX_SM0) must not be paced by UART"
        );
        assert_eq!(sys.dma.read_reg(CH_TRANS_COUNT), 4);
        assert_eq!(sys.bus.read8(&(), dst_addr).unwrap(), 0xAB);
    }

    #[test]
    fn dma_bus_reaches_pio_registers() {
        let mut sys = Rp2350System::new();
        let mut dbus = sys.make_dma_bus();
        assert!(dbus.write32(PIO0_BASE + PIO_TXF0, 0xdead_beef));
        assert!(dbus.write32(PIO0_BASE + 0x048, 0xe001));
        assert!(dbus.write32(PIO0_BASE, 1));
        assert!(dbus.read32(PIO0_BASE + 4).is_some());
        assert_eq!(sys.periph.pio0.fifo[0].tx_pop(), Some(0xdead_beef));
    }
    #[test]
    fn dma_bus_from_pio_pops_rxf() {
        let mut sys = Rp2350System::new();
        sys.periph.pio0.fifo[1].rx_push(0xC0FFEE00);
        {
            let mut dbus = sys.make_dma_bus();
            let got = dbus.read32(PIO0_BASE + PIO_RXF0 + 4).expect("RXF1 read OK");
            assert_eq!(got, 0xC0FFEE00, "DMA RXF pop must return pushed value");
        }
        // The FIFO entry was destructively popped.
        assert!(sys.periph.pio0.fifo[1].rx_empty(), "DMA RXF read must pop");
    }

    /// Subsystem order reversal (DMA → PIO) must preserve P1 behavior: an
    /// existing PIO-only test (SET PINS without DMA traffic) still drives
    /// pin 0 high within the same tick budget. Catches accidental
    /// regressions where the order change broke pure-PIO programs.
    #[test]
    fn p1_set_pins_unchanged_under_p2_subsystem_order() {
        let mut sys = Rp2350System::new();
        park_core0_b_dot(&mut sys);

        sys.periph.pio0.instr_mem[0] = 0xE081; // SET PINDIRS,1
        sys.periph.pio0.instr_mem[1] = 0xE001; // SET PINS,1
        sys.periph.pio0.instr_mem[2] = 0x0001; // JMP 1
        sys.periph.pio0.sm_config[0].set_base = 0;
        sys.periph.pio0.sm_config[0].set_count = 1;
        sys.periph.pio0.set_ctrl(0x1, Tick(0));
        set_funcsel(&mut sys, 0, FUNCSEL_PIO0);

        for _ in 0..4 {
            assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
        }
        assert_ne!(
            sys.resolved_gpio.out() & 1,
            0,
            "P1 SET PINS path must still drive pin 0 under DMA→PIO order"
        );
    }

    // ---- impl RttMemory for Rp2350System ----

    #[test]
    fn rtt_memory_round_trip_sram() {
        // The RTT control block lives in SRAM. The test requires the SoC's
        // RttMemory impl to round-trip arbitrary byte sequences against the
        // canonical SRAM range (0x2000_0000..0x2008_2000 for RP2350's 520KB).
        use mimop::rtt_poller::RttMemory;
        let mut sys = Rp2350System::new();

        let addr = 0x2000_1000u32;
        let payload: &[u8] = b"\xDE\xAD\xBE\xEF rtt-cb";
        let n = sys.write_memory(addr, payload);
        assert_eq!(n, payload.len(), "all bytes accepted into SRAM");

        let mut readback = vec![0u8; payload.len()];
        let m = sys.read_memory(addr, &mut readback);
        assert_eq!(m, payload.len(), "all bytes read back from SRAM");
        assert_eq!(readback, payload);
    }

    #[test]
    fn rtt_write_longer_than_two_granules_clears_a_middle_reservation() {
        // A 48-byte host write covers three 16-byte granules; core0's
        // reservation on the middle one must be cleared (not just the
        // first/last granule of the write).
        use mimop::rtt_poller::RttMemory;
        let mut sys = Rp2350System::new();
        assert!(sys.global_monitor.exclusive_read(0, 0x2000_2010, 4));
        assert_eq!(sys.write_memory(0x2000_2000, &[0u8; 48]), 48);
        assert_eq!(sys.global_monitor.reservation(0), None);
    }

    #[test]
    fn host_debug_reads_never_claim_sio_spinlocks() {
        // "Debugger/peek reads must not claim": the host read paths do not
        // decode MMIO at all, so a peek of SPINLOCK0..31 returns nothing and
        // leaves SPINLOCK_ST untouched. If MMIO peeks are added later they
        // must go through `Sio::debug_read`, not `Sio::read`.
        use mimop::rtt_poller::RttMemory;
        let sys = Rp2350System::new();
        let mut buf = [0u8; 0x80];
        assert_eq!(sys.read_memory(0xD000_0100, &mut buf), 0);
        assert_eq!(
            sys.read_memory_u64(0xD000_0100, mimop::assert_dsl::MemWidth::U32),
            None
        );
        assert_eq!(sys.periph.sio.spinlock_state(), 0);
    }

    #[test]
    fn rtt_memory_partial_at_sram_end() {
        // RP2350 SRAM ends at 0x2008_2000 (520KB). A write straddling the
        // top boundary must short-circuit cleanly — RttPoller relies on a
        // partial return count (no panic).
        use mimop::rtt_poller::RttMemory;
        let mut sys = Rp2350System::new();

        // Last 4 bytes of SRAM start at 0x2008_2000 - 4 = 0x2008_1FFC.
        let addr = 0x2008_1FFCu32;
        let payload = [0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF];
        let n = sys.write_memory(addr, &payload);
        assert_eq!(n, 4, "only the in-range bytes are written");

        let mut readback = [0u8; 6];
        let m = sys.read_memory(addr, &mut readback);
        assert_eq!(m, 4, "read also stops at the SRAM boundary");
        assert_eq!(&readback[..4], &payload[..4]);
    }

    #[test]
    fn rtt_memory_unmapped_returns_zero() {
        use mimop::rtt_poller::RttMemory;
        let mut sys = Rp2350System::new();
        // A gap between XIP and SRAM (e.g. 0x1800_0000) is unmapped.
        let mut buf = [0u8; 4];
        let n = sys.read_memory(0x1800_0000, &mut buf);
        assert_eq!(n, 0);
        let n = sys.write_memory(0x1800_0000, &[1, 2, 3, 4]);
        assert_eq!(n, 0);
    }

    // ---- RttPoller honors the 520 KB SRAM range on RP2350 ----

    #[test]
    fn rtt_poller_with_rp2350_range_polls_upper_sram() {
        // End-to-end check that the SoC-parametric RttPollerConfig path
        // accepts an RTT control block + ring buffer placed in the
        // RP2350 upper SRAM half (>= 0x2004_2000). Before the
        // RP2040-default 264KB window would silently drop these.
        use mimop::rtt::RTT_ID;
        use mimop::rtt_poller::{RttMemory, RttPoller, RttPollerConfig};

        let mut sys = Rp2350System::new();
        let cb_addr = 0x2007_8000u32;
        let ring_addr = 0x2007_C000u32;
        let payload: &[u8] = b"rp2350-rtt";
        let ring_size = 64u32;

        // RTT header.
        sys.write_memory(cb_addr, &RTT_ID);
        sys.write_memory(cb_addr + 16, &1u32.to_le_bytes()); // max_up_channels
        sys.write_memory(cb_addr + 20, &0u32.to_le_bytes()); // max_down_channels
        // Channel 0 descriptor.
        sys.write_memory(cb_addr + 24, &0u32.to_le_bytes()); // name_ptr
        sys.write_memory(cb_addr + 28, &ring_addr.to_le_bytes());
        sys.write_memory(cb_addr + 32, &ring_size.to_le_bytes());
        sys.write_memory(cb_addr + 36, &(payload.len() as u32).to_le_bytes()); // write_offset
        sys.write_memory(cb_addr + 40, &0u32.to_le_bytes()); // read_offset
        sys.write_memory(cb_addr + 44, &0u32.to_le_bytes()); // flags
        sys.write_memory(ring_addr, payload);

        let config = RttPollerConfig {
            symbol_addr: Some(cb_addr),
            sram_base: 0x2000_0000,
            sram_size: 520 * 1024,
        };
        let mut poller = RttPoller::with_config(config);
        let mem: &mut dyn RttMemory = &mut sys;
        let (data, is_defmt) = poller.poll(mem).expect("RP2350 upper SRAM RTT");
        assert_eq!(&data, payload);
        assert!(!is_defmt);
    }

    // ---- ProfileCounters subset on the step_one hot path ----

    #[test]
    fn profile_json_returns_full_schema_not_empty_dict() {
        let sys = Rp2350System::new();
        let json = sys.profile.to_json();
        // The schema must always include the full set of fields, even when
        // the `profile` feature is off.
        for field in [
            "total_steps",
            "cpu_steps",
            "gpio_resolves",
            "irq_checks",
            "irq_entries",
            "timer_settles",
        ] {
            assert!(json.contains(field), "field {field} missing from {json}");
        }
        // serde_json sanity-parse so callers can rely on JSON shape.
        let parsed: serde_json::Value = serde_json::from_str(&json).expect("valid JSON");
        assert!(parsed["total_steps"].is_number());
    }

    /// With the `profile` feature on, `step_one` increments the subset of
    /// counters wired. We park core0 in a tight `B .` loop so
    /// progress is deterministic and SoC-internal (no UART/PIO/Timer noise).
    #[cfg(feature = "profile")]
    #[test]
    fn profile_total_steps_matches_step_one_call_count() {
        let mut sys = Rp2350System::new();
        // Park core0 on a `B .` (0xE7FE) in SRAM, single-core so cpu_steps
        // increments by exactly one per step_one.
        let pc = 0x2000_0000u32;
        sys.bus.sram_mut().load(pc, &0xE7FEu16.to_le_bytes());
        let CpuCore::Arm(state) = &mut sys.core0 else {
            unreachable!("default arch is ARM/ARM");
        };
        state.reg.set_pc(pc);
        state.reg.set_sp_main(0x2008_0000);

        let n = 50u64;
        for _ in 0..n {
            assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
        }
        assert_eq!(sys.profile.total_steps, n, "one bump per step_one");
        assert_eq!(
            sys.profile.cpu_steps, n,
            "single-core ⇒ one CPU retire per step_one"
        );
        assert_eq!(
            sys.profile.timer_settles, n,
            "settle_timer_irqs runs every tick"
        );
        // IRQ checks: one per core per step_one. core1 dormant ⇒ exactly n.
        assert_eq!(sys.profile.irq_checks, n);
        // No IO_BANK0 / SIO / PIO touched ⇒ no GPIO dirty pulse ⇒ no resolve.
        assert_eq!(
            sys.profile.gpio_resolves, 0,
            "idle CPU loop does not flip gpio_dirty"
        );
        assert_eq!(
            sys.profile.irq_entries, 0,
            "no NVIC source pending ⇒ no exception entry"
        );
    }

    /// Dual-core variant of the above: with both cores parked on a `B .`
    /// loop, each `step_one` retires one instruction on core0 *and* core1,
    /// so `cpu_steps == 2 * total_steps`. Locks the smart-friend §C
    /// per-core counting contract through the real `step_one` path.
    #[cfg(feature = "profile")]
    #[test]
    fn profile_cpu_steps_counts_both_cores_when_core1_running() {
        let mut sys = Rp2350System::new();
        let pc = 0x2000_0000u32;
        // Single `B .` halfword reused by both cores — they execute in
        // place from the same SRAM slot, no aliasing concerns (read-only).
        sys.bus.sram_mut().load(pc, &0xE7FEu16.to_le_bytes());
        let CpuCore::Arm(state0) = &mut sys.core0 else {
            unreachable!("default arch is ARM/ARM");
        };
        state0.reg.set_pc(pc);
        state0.reg.set_sp_main(0x2008_0000);

        // launch_core1 also installs PC/SP and clears WFE/event/exception
        // state on core1 — exactly what the SDK contract documents.
        sys.launch_core1(pc, 0x2007_0000, 0x2000_2000);
        assert!(sys.core1_running);

        let n = 30u64;
        for _ in 0..n {
            assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
        }
        assert_eq!(sys.profile.total_steps, n);
        assert_eq!(
            sys.profile.cpu_steps,
            2 * n,
            "both cores retire one instruction per step_one"
        );
    }

    /// WFE corner of the dual-core contract: a core sleeping on WFE
    /// short-circuits `step_core` before `inc_cpu_steps`, so only the
    /// awake core contributes to `cpu_steps`. We force core1 to sleep by
    /// flipping `wfe_sleeping[1]` directly (the same hook the WFE-wake
    /// tests at L3741/L4031 use) so the test stays focused on the
    /// counter contract, not on issuing a WFE instruction.
    #[cfg(feature = "profile")]
    #[test]
    fn profile_cpu_steps_skips_wfe_sleeping_core() {
        let mut sys = Rp2350System::new();
        let pc = 0x2000_0000u32;
        sys.bus.sram_mut().load(pc, &0xE7FEu16.to_le_bytes());
        let CpuCore::Arm(state0) = &mut sys.core0 else {
            unreachable!("default arch is ARM/ARM");
        };
        state0.reg.set_pc(pc);
        state0.reg.set_sp_main(0x2008_0000);

        sys.launch_core1(pc, 0x2007_0000, 0x2000_2000);
        // Put core1 to sleep on WFE *after* launch (launch clears the flag).
        // Nothing in this idle loop ever sets the event register, so core1
        // stays asleep for the whole test.
        sys.wfe_sleeping[1] = true;

        let n = 30u64;
        for _ in 0..n {
            assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
        }
        assert!(sys.is_wfe_sleeping(1), "core1 must remain WFE-sleeping");
        assert_eq!(sys.profile.total_steps, n);
        assert_eq!(
            sys.profile.cpu_steps, n,
            "core1 WFE-sleeping ⇒ only core0 contributes to cpu_steps"
        );
    }

    // --- WF-E: baud-rate paced UART RX ---

    /// Configure UART0 for 8N1 @ ~115200 baud on the 48 MHz clk_peri.
    /// The divisors are identical to RP2040's — only the tick clock differs
    /// (150 MHz here), which is exactly what the pacing maths must absorb.
    fn init_uart0_115200(sys: &mut Rp2350System) {
        sys.periph.uart0.write(0x024, 26); // UARTIBRD
        sys.periph.uart0.write(0x028, 3); // UARTFBRD
        sys.periph.uart0.write(0x02C, 0b11 << 5); // UARTLCR_H: 8 data bits
        sys.periph.uart0.write(0x030, 1 | (1 << 8) | (1 << 9)); // UARTEN|TXE|RXE
    }

    #[test]
    fn sleeping_uart_misses_frame_on_last_gated_tick() {
        let mut sys = Rp2350System::new();
        init_uart0_115200(&mut sys);
        let UartRxAccept::Accepted {
            due_tick: Some(due),
        } = sys.push_uart_rx_paced(0, b'Z')
        else {
            panic!()
        };
        sys.wfi_sleeping[0] = true;
        sys.periph
            .sysctrl
            .clocks
            .write(0xb8, 1 << 22, WriteKind::Clr, 0);
        sys.apply_gates(true);
        sys.run_quiet_cores::<true, true>(Tick(due), false);
        assert!(!sys.periph.uart0.has_pending_rx());
    }

    #[test]
    fn paced_uart_rx_becomes_visible_after_one_frame_time() {
        let mut sys = Rp2350System::new();
        install_idle_b_dot_loop(&mut sys);
        init_uart0_115200(&mut sys);

        let due = match sys.push_uart_rx_paced(0, b'Z') {
            UartRxAccept::Accepted { due_tick } => due_tick.unwrap(),
            other => panic!("byte should have been accepted, got {other:?}"),
        };
        // Same 86.8 µs of wire time as RP2040, in 150 MHz ticks.
        assert_eq!(due, 13023);

        // RP2350's `step_one` advances the tick *before* dispatching
        // peripherals, so the commit happens on the step that lands on `due`.
        let mut arrived_at = None;
        while arrived_at.is_none() {
            let tick = sys.current_tick.0;
            assert!(tick <= due, "byte never arrived by its due tick");
            assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
            if sys.periph.uart0.rx_available() {
                arrived_at = Some(sys.current_tick.0);
            }
        }
        assert_eq!(arrived_at, Some(due));
        assert_eq!(sys.periph.uart0.read_dr() & 0xFF, b'Z' as u32);
    }

    #[test]
    fn paced_uart_rx_reports_why_a_cold_boot_paste_is_dropped() {
        let mut sys = Rp2350System::new();
        assert_eq!(
            sys.push_uart_rx_paced(0, b'A'),
            UartRxAccept::ReceiverDisabled
        );
        sys.periph.uart0.write(0x030, 1 | (1 << 9));
        assert_eq!(
            sys.push_uart_rx_paced(0, b'A'),
            UartRxAccept::BaudUnconfigured
        );
        assert_eq!(sys.push_uart_rx_paced(9, b'A'), UartRxAccept::UnknownPort);
        assert!(!sys.periph.uart0.rx_available());
    }

    #[test]
    fn uart1_paced_rx_is_independent_of_uart0() {
        let mut sys = Rp2350System::new();
        init_uart0_115200(&mut sys);
        sys.periph.uart1.write(0x024, 26);
        sys.periph.uart1.write(0x028, 3);
        sys.periph.uart1.write(0x02C, 0b11 << 5);
        sys.periph.uart1.write(0x030, 1 | (1 << 9));

        assert!(sys.push_uart_rx_paced(1, b'B').is_accepted());
        assert!(
            !sys.periph.uart0.has_pending_rx(),
            "UART0 wire must stay idle"
        );
        assert!(sys.periph.uart1.has_pending_rx());
    }

    // -- HSTX raw path ------------------------------------

    use crate::hstx::{DREQ_HSTX, FUNCSEL_HSTX, HSTX_CTRL_BASE, HSTX_FIFO_BASE, HstxSample};

    const HSTX_CSR: u32 = HSTX_CTRL_BASE;
    const HSTX_FIFO_STAT: u32 = HSTX_FIFO_BASE;
    const HSTX_FIFO_WR: u32 = HSTX_FIFO_BASE + 4;

    fn hstx_bit(i: u32) -> u32 {
        HSTX_CTRL_BASE + 0x04 + 4 * i
    }

    /// clk_hstx from clk_sys. CLK_HSTX_DIV.INT = 0 divides by 4.
    fn start_clk_hstx(sys: &mut Rp2350System, div: u32) {
        sysbus_write32(sys, 0x4001_0058, (div & 3) << 16);
        sysbus_write32(sys, 0x4001_0054, 1 << 11);
    }

    /// CSR: EN, SHIFT, N_SHIFTS, CLKDIV=1, CLKPHASE=0, EXPAND_EN=0.
    fn hstx_csr(en: bool, shift: u32, n_shifts: u32) -> u32 {
        (en as u32) | (shift << 8) | (n_shifts << 16) | (1 << 28)
    }

    fn sysbus_read32(sys: &mut Rp2350System, addr: u32) -> u32 {
        let mut effects = BusEffects::default();
        let mut sb = SystemBus {
            bus: &mut sys.bus,
            periph: &mut sys.periph,
            dma: &mut sys.dma,
            monitor: &mut sys.global_monitor,
            tick: sys.current_tick,
            local: CoreBusBinding {
                arm_privileged: Some(true),
                nvic: &mut sys.nvic0,
                scs: &mut sys.scs0,
                irq_mask: crate::nvic::IrqMask::default(),
                core_id: 0,
            },
            effects: &mut effects,
        };
        sb.read32(&(), addr).expect("MMIO read32")
    }

    #[test]
    fn decode_mmio_classifies_hstx_ctrl_and_fifo() {
        assert_eq!(
            decode_mmio(HSTX_CTRL_BASE + 0x24),
            MmioRegion::HstxCtrl {
                offset: 0x24,
                write_kind: WriteKind::Normal
            }
        );
        assert_eq!(
            decode_mmio(HSTX_CTRL_BASE + 0x2000),
            MmioRegion::HstxCtrl {
                offset: 0,
                write_kind: WriteKind::Set
            }
        );
        assert_eq!(
            decode_mmio(HSTX_FIFO_BASE + 4),
            MmioRegion::HstxFifo {
                offset: 4,
                write_kind: WriteKind::Normal
            }
        );
        assert_eq!(
            decode_mmio(HSTX_FIFO_BASE + 0x3000),
            MmioRegion::HstxFifo {
                offset: 0,
                write_kind: WriteKind::Clr
            }
        );
        assert!(!matches!(
            decode_mmio(HSTX_FIFO_BASE + 0x8000),
            MmioRegion::HstxFifo { .. }
        ));
        assert!(!matches!(
            decode_mmio(HSTX_CTRL_BASE + 0x8000),
            MmioRegion::HstxCtrl { .. }
        ));
    }

    #[test]
    fn restored_pio2_uses_rp2350_mmio_layout() {
        use mimop::state::SaveState;
        let mut sys = Rp2350System::new();
        let addr = PIO2_BASE + RP2350_PIO_MAP.irq0_intf;
        sysbus_write32(&mut sys, addr, 0x11);
        let bytes = sys.save_state().unwrap();
        let mut restored = Rp2350System::new();
        restored.restore_state(&bytes).unwrap();
        assert_eq!(sysbus_read32(&mut restored, addr), 0x11);
        sysbus_write32(&mut restored, addr, 0x22);
        assert_eq!(sysbus_read32(&mut restored, addr), 0x22);
        sysbus_write32(&mut sys, addr, 0x22);
        assert!(restored.save_state().unwrap() == sys.save_state().unwrap());
    }

    #[test]
    fn hstx_mmio_round_trip_via_system_bus() {
        let mut sys = Rp2350System::new();
        start_clk_hstx(&mut sys, 1);
        assert_eq!(sysbus_read32(&mut sys, HSTX_CSR), 0x1005_0600, "CSR reset");
        assert_eq!(sysbus_read32(&mut sys, HSTX_CTRL_BASE + 0x24), 0x0100_0100);
        // SET / CLR alias on BIT2 (APB atomic alias handled by the bus decode).
        sysbus_write32(&mut sys, hstx_bit(2), 0x0000_0102);
        sysbus_write32(&mut sys, hstx_bit(2) + 0x2000, 0x0001_0000);
        assert_eq!(sysbus_read32(&mut sys, hstx_bit(2)), 0x0001_0102);
        sysbus_write32(&mut sys, hstx_bit(2) + 0x3000, 0x0000_0100);
        assert_eq!(sysbus_read32(&mut sys, hstx_bit(2)), 0x0001_0002);

        // FIFO: STAT empty, push, FIFO reads 0, overflow → WOF, W1C.
        assert_eq!(sysbus_read32(&mut sys, HSTX_FIFO_STAT), 1 << 9);
        for i in 0..9 {
            sysbus_write32(&mut sys, HSTX_FIFO_WR, i);
        }
        assert_eq!(sysbus_read32(&mut sys, HSTX_FIFO_WR), 0);
        assert_eq!(
            sysbus_read32(&mut sys, HSTX_FIFO_STAT),
            8 | (1 << 8) | (1 << 10)
        );
        sysbus_write32(&mut sys, HSTX_FIFO_STAT, 1 << 10);
        assert_eq!(sysbus_read32(&mut sys, HSTX_FIFO_STAT), 8 | (1 << 8));
        assert_eq!(sys.periph.hstx.fifo_level(), 8);
    }

    #[test]
    fn assemble_dreq_hstx_is_fifo_not_full() {
        assert_eq!(DREQ_HSTX, 52, "pico-sdk dreq.h DREQ_HSTX");
        let mut sys = Rp2350System::new();
        assert_ne!(sys.assemble_dreq() & (1u64 << 52), 0, "empty → asserted");
        for i in 0..7 {
            sys.periph.hstx.push_fifo(i);
        }
        assert_ne!(sys.assemble_dreq() & (1u64 << 52), 0, "7/8 → asserted");
        sys.periph.hstx.push_fifo(7);
        assert_eq!(sys.assemble_dreq() & (1u64 << 52), 0, "full → deasserted");
    }

    #[test]
    fn dma_bus_hstx_registers_and_subword_pushes_one_entry() {
        let mut sys = Rp2350System::new();
        start_clk_hstx(&mut sys, 1);
        {
            let mut dbus = sys.make_dma_bus();
            assert!(dbus.write32(HSTX_FIFO_WR, 0xDEAD_BEEF));
            assert!(dbus.write8(HSTX_FIFO_WR, 0xA5), "byte → one push");
            assert!(dbus.write16(HSTX_FIFO_WR + 2, 0x1234), "half → one push");
            assert!(dbus.write32(HSTX_CSR, 0x1005_0600));
            assert!(dbus.write32(HSTX_FIFO_STAT, 1 << 10));
            assert!(dbus.read32(HSTX_FIFO_STAT).is_some());
        }
        assert_eq!(sys.periph.hstx.fifo_level(), 3);
        assert_eq!(sys.periph.hstx.read_ctrl(0), 0x1005_0600, "CSR untouched");
        // Drain through the shifter: 8 pins = byte lanes, N_SHIFTS=2,
        // SHIFT=16 → (P,N) = (b0,b1) then (b2,b3).
        sys.periph.hstx.enable_trace(64);
        for i in 0..8 {
            sys.periph
                .hstx
                .write_ctrl(0x04 + 4 * i, i | ((i + 8) << 8), WriteKind::Normal);
        }
        sys.periph
            .hstx
            .write_ctrl(0, hstx_csr(true, 16, 2), WriteKind::Normal);
        for t in 0..8 {
            sys.periph.hstx.step_cycle(Tick(t), 0);
        }
        let got = words_from_samples(&sys.periph.hstx.take_trace());
        assert_eq!(got, [0xDEAD_BEEF, 0xa5a5_a5a5, 0x1234_1234]);
    }

    /// Reassemble 32-bit words from byte-lane samples (N_SHIFTS=2,
    /// SHIFT=16, BITi.SEL_P=i / SEL_N=i+8).
    fn words_from_samples(s: &[HstxSample]) -> Vec<u32> {
        let sh: Vec<_> = s.iter().filter(|x| x.shifted).collect();
        sh.chunks(2)
            .map(|c| {
                c[0].p as u32
                    | ((c[0].n as u32) << 8)
                    | ((c[1].p as u32) << 16)
                    | ((c[1].n as u32) << 24)
            })
            .collect()
    }

    /// Headline E2E: SRAM buffer → DMA (paced by DREQ 52) → HSTX FIFO →
    /// output shifter → (P,N) samples. The test prefills with EN=0 and the
    /// channel parks when the FIFO is full (DREQ drops); then it enables the
    /// HSTX via MMIO and the whole buffer streams out in order, no bubbles.
    #[test]
    fn dma_paced_by_dreq_hstx_streams_buffer_to_output_samples() {
        let mut sys = Rp2350System::new();
        start_clk_hstx(&mut sys, 1);
        install_idle_b_dot_loop(&mut sys);
        sys.periph.hstx.enable_trace(1024);

        const N: u32 = 24;
        let src = 0x2000_3000u32;
        let buf: Vec<u32> = (0..N)
            .map(|i| 0x0101_0101u32.wrapping_mul(i + 1) ^ 0xA5C3_0F96)
            .collect();
        for (i, w) in buf.iter().enumerate() {
            sys.bus
                .sram_mut()
                .load(src + 4 * i as u32, &w.to_le_bytes());
        }
        for i in 0..8 {
            sysbus_write32(&mut sys, hstx_bit(i), i | ((i + 8) << 8));
        }
        program_ch0_m2m(
            &mut sys,
            src,
            HSTX_FIFO_WR,
            N,
            CTRL_EN | CTRL_DATA_SIZE_WORD | CTRL_INCR_READ | ctrl_treq(DREQ_HSTX),
        );

        for _ in 0..40 {
            assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
        }
        assert!(
            sys.periph.hstx.fifo_full(),
            "prefill fills the FIFO with EN=0"
        );
        assert_eq!(sys.assemble_dreq() & (1u64 << DREQ_HSTX), 0, "DREQ low");
        assert_eq!(sys.dma.read_reg(CH_TRANS_COUNT), N - 8, "channel parked");
        assert!(
            sys.periph.hstx.take_trace().is_empty(),
            "nothing shifted yet"
        );

        sysbus_write32(&mut sys, HSTX_CSR, hstx_csr(true, 16, 2));
        for _ in 0..(2 * N + 20) {
            assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
        }
        assert!(!sys.dma.has_active_channels(), "channel completed");
        let trace = sys.periph.hstx.take_trace();
        assert!(trace.iter().all(|s| s.shifted));
        let ticks: Vec<u64> = trace.iter().map(|s| s.tick.0).collect();
        assert!(
            ticks.windows(2).all(|w| w[1] == w[0] + 1),
            "continuous output: DMA keeps up with one word per 2 cycles"
        );
        assert_eq!(words_from_samples(&trace), buf);
        assert!(!sys.periph.hstx.is_active(), "idle after the buffer drains");
    }

    #[test]
    fn hstx_runs_at_the_rate_of_its_clock() {
        for (div, spacing) in [(1, 1), (2, 2), (4, 4)] {
            let mut sys = Rp2350System::new();
            install_idle_b_dot_loop(&mut sys);
            sys.periph.hstx.enable_trace(64);
            sys.periph
                .hstx
                .write_ctrl(0, hstx_csr(true, 1, 8), WriteKind::Normal);
            sysbus_write32(&mut sys, HSTX_FIFO_WR, 0xa5);
            for _ in 0..20 {
                assert!(sys.step_one());
            }
            assert!(sys.periph.hstx.take_trace().is_empty(), "clock off");
            start_clk_hstx(&mut sys, div);
            for _ in 0..40 {
                assert!(sys.step_one());
            }
            let trace = sys.periph.hstx.take_trace();
            assert_eq!(trace.len(), 8);
            assert!(
                trace
                    .windows(2)
                    .all(|w| w[1].tick.0 - w[0].tick.0 == spacing)
            );
        }
    }

    /// §12.11.6: outputs 12-19 of the PIO reach indices 24-31.
    #[test]
    fn coupled_hstx_repeats_a_pio_pin_one_cycle_later() {
        use mimop::state::SaveState;
        let mut sys = Rp2350System::new();
        install_idle_b_dot_loop(&mut sys);
        start_clk_hstx(&mut sys, 1);
        arm_pio_set_pins_loop(&mut sys.periph.pio1, 13, 1, 1, Tick(0));
        sys.periph.pio1.instr_mem[1] = 0xe200; // SET PINS, 0 [2]
        set_funcsel(&mut sys, 12, FUNCSEL_HSTX);
        sysbus_write32(&mut sys, hstx_bit(0), 25 | 25 << 8);
        sysbus_write32(&mut sys, HSTX_CSR, hstx_csr(true, 0, 1) | 1 << 4 | 1 << 5);
        let mut batched = sys.fork().unwrap();
        let mut pio = vec![];
        let mut pad = vec![];
        for _ in 0..40 {
            assert!(sys.step_one());
            pio.push(sys.periph.pio1.gpio_out() >> 13 & 1 != 0);
            pad.push(sys.resolved_gpio.is_output_high(12));
        }
        assert!(pio.contains(&true) && pio.contains(&false));
        assert_eq!(pad[1..], pio[..39]);
        batched.run_until(sys.current_tick);
        assert_eq!(sys.save_state().unwrap(), batched.save_state().unwrap());
    }

    /// Subsystem order CPU -> DMA -> HSTX: with HSTX enabled and starved, a
    /// word the DMA pushes in tick T is shifted out in the same tick T.
    #[test]
    fn dma_push_reaches_hstx_shifter_in_the_same_tick() {
        let mut sys = Rp2350System::new();
        start_clk_hstx(&mut sys, 1);
        install_idle_b_dot_loop(&mut sys);
        sys.periph.hstx.enable_trace(64);
        let src = 0x2000_3000u32;
        sys.bus.sram_mut().load(src, &0x0403_0201u32.to_le_bytes());
        for i in 0..8 {
            sysbus_write32(&mut sys, hstx_bit(i), i | ((i + 8) << 8));
        }
        sysbus_write32(&mut sys, HSTX_CSR, hstx_csr(true, 16, 2));
        program_ch0_m2m(
            &mut sys,
            src,
            HSTX_FIFO_WR,
            1,
            CTRL_EN | CTRL_DATA_SIZE_WORD | CTRL_INCR_READ | ctrl_treq(DREQ_HSTX),
        );
        assert!(sys.dma.has_active_channels());
        assert_eq!(
            sys.periph.hstx.fifo_level(),
            0,
            "HSTX starved before the DMA"
        );
        let mut write_tick = None;
        for _ in 0..20 {
            assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
            if !sys.dma.has_active_channels() {
                write_tick = Some(sys.current_tick.0);
                break;
            }
        }
        let write_tick = write_tick.expect("DMA transferred the word");
        let trace = sys.periph.hstx.take_trace();
        assert_eq!(trace.len(), 1, "shifted in the DMA write tick");
        assert!(trace[0].shifted);
        assert_eq!(trace[0].tick.0, write_tick);
        assert_eq!((trace[0].p, trace[0].n), (0x01, 0x02));
        assert_eq!(sys.periph.hstx.fifo_level(), 0);
    }

    /// HSTX output on GPIO12..19 via FUNCSEL 0: the pad shows the
    /// end-of-cycle (N) value with OE forced on. FUNCSEL 0 on a non-HSTX
    /// pin (GPIO0, GPIO20) must not connect to HSTX.
    #[test]
    fn hstx_funcsel_drives_gpio12_to_19_with_end_of_cycle_n_level() {
        let mut sys = Rp2350System::new();
        start_clk_hstx(&mut sys, 1);
        park_core0_b_dot(&mut sys);
        for pin in 12..20 {
            set_funcsel(&mut sys, pin, FUNCSEL_HSTX);
        }
        set_funcsel(&mut sys, 0, FUNCSEL_HSTX);
        set_funcsel(&mut sys, 20, FUNCSEL_HSTX);
        // BITi: P = bit i, N = bit i+8 (so P and N differ).
        for i in 0..8 {
            sysbus_write32(&mut sys, hstx_bit(i), i | ((i + 8) << 8));
        }
        sysbus_write32(&mut sys, HSTX_CSR, hstx_csr(true, 16, 2));
        sysbus_write32(&mut sys, HSTX_FIFO_WR, 0x3C5A_0FF0);
        assert!(sys.step_one());
        let out = sys.resolved_gpio.out();
        let oe = sys.resolved_gpio.oe();
        assert_eq!((out >> 12) & 0xff, 0x0F, "N of cycle 0 = byte1");
        assert_eq!((oe >> 12) & 0xff, 0xff, "OE forced on");
        assert_eq!(oe & !(0xff << 12), 0, "GPIO0/20 FUNCSEL 0 not driven");
        assert!(sys.step_one());
        assert_eq!((sys.resolved_gpio.out() >> 12) & 0xff, 0x3C, "cycle 1 N");
        // Underflow: pads hold.
        for _ in 0..4 {
            assert!(sys.step_one());
        }
        assert_eq!((sys.resolved_gpio.out() >> 12) & 0xff, 0x3C, "hold");
        // Switching GPIO13 back to SIO (via the IO_BANK0 MMIO path) releases it.
        sysbus_write32(&mut sys, IO_BANK0_BASE + 0x004 + 13 * 8, FUNCSEL_SIO as u32);
        sys.gpio_dirty = true;
        assert!(sys.step_one());
        assert_eq!((sys.resolved_gpio.oe() >> 13) & 1, 0);
    }

    #[test]
    fn hstx_idle_fast_path_rearms_on_fifo_write_and_en_rise() {
        let mut sys = Rp2350System::new();
        start_clk_hstx(&mut sys, 1);
        park_core0_b_dot(&mut sys);
        sys.periph.hstx.enable_trace(64);
        sysbus_write32(&mut sys, HSTX_FIFO_WR, 0x1);
        for _ in 0..5 {
            assert!(sys.step_one());
        }
        assert!(
            sys.periph.hstx.take_trace().is_empty(),
            "EN=0: FIFO not popped"
        );
        assert_eq!(sys.periph.hstx.fifo_level(), 1);
        sysbus_write32(&mut sys, HSTX_CSR, hstx_csr(true, 0, 1));
        let t0 = sys.current_tick.0;
        assert!(sys.step_one());
        let s = sys.periph.hstx.take_trace();
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].tick.0, t0 + 1, "stepped in the tick after EN rise");
        for _ in 0..5 {
            assert!(sys.step_one());
        }
        assert!(sys.periph.hstx.take_trace().is_empty(), "idle while empty");
        sysbus_write32(&mut sys, HSTX_FIFO_WR, 0x2);
        assert!(sys.step_one());
        assert_eq!(sys.periph.hstx.take_trace().len(), 1, "FIFO write re-arms");
    }

    fn sysbus_write8(sys: &mut Rp2350System, addr: u32, value: u8) {
        let mut effects = BusEffects::default();
        let mut sb = SystemBus {
            bus: &mut sys.bus,
            periph: &mut sys.periph,
            dma: &mut sys.dma,
            monitor: &mut sys.global_monitor,
            tick: sys.current_tick,
            local: CoreBusBinding {
                arm_privileged: Some(true),
                nvic: &mut sys.nvic0,
                scs: &mut sys.scs0,
                irq_mask: crate::nvic::IrqMask::default(),
                core_id: 0,
            },
            effects: &mut effects,
        };
        sb.write8(&(), addr, value).expect("MMIO write8");
    }

    /// CPU byte stores: one FIFO push per store (no RMW), and a byte store
    /// to STAT only clears WOF when bit 10 is actually written as 1.
    #[test]
    fn hstx_cpu_byte_stores_to_fifo_block() {
        let mut sys = Rp2350System::new();
        sysbus_write8(&mut sys, HSTX_FIFO_WR + 1, 0x5A);
        assert_eq!(sys.periph.hstx.fifo_level(), 1, "byte store = one push");
        for i in 0..8 {
            sysbus_write32(&mut sys, HSTX_FIFO_WR, i); // 7 fit, 1 overflows
        }
        let wof = 1 << 10;
        assert_ne!(sysbus_read32(&mut sys, HSTX_FIFO_STAT) & wof, 0);
        sysbus_write8(&mut sys, HSTX_FIFO_STAT, 0x00);
        sysbus_write8(&mut sys, HSTX_FIFO_STAT + 1, 0x00);
        assert_ne!(
            sysbus_read32(&mut sys, HSTX_FIFO_STAT) & wof,
            0,
            "writing 0 to the WOF byte (or another byte) keeps WOF"
        );
        sysbus_write8(&mut sys, HSTX_FIFO_STAT + 1, 0x04);
        assert_eq!(sysbus_read32(&mut sys, HSTX_FIFO_STAT) & wof, 0);
    }

    #[test]
    fn snapshot_captures_hstx_state() {
        let mut sys = Rp2350System::new();
        start_clk_hstx(&mut sys, 1);
        sys.periph.hstx.push_fifo(7);
        sysbus_write32(&mut sys, HSTX_CSR, hstx_csr(false, 1, 4));
        let mut rec = crate::snapshot::SnapshotRecorder::new();
        rec.capture(&sys, "hstx");
        let snap = &rec.all()[0].hstx;
        assert_eq!(snap.csr, hstx_csr(false, 1, 4));
        assert_eq!(snap.fifo_stat, 1);
        assert_eq!(snap.expander, crate::hstx::ExpanderState::NeedCommand);
        assert_eq!((snap.pad_p, snap.pad_n), (0, 0));
        assert_eq!(snap.datapath.fifo_level, 1);
        assert_eq!(snap.datapath.fifo[0], 7);
        assert_eq!(snap.datapath.clk_phase, 0, "held at CLKPHASE while EN=0");

        // Mid-flight datapath differences that are invisible through CSR /
        // STAT / expander state / pads must still show up in the snapshot.
        let mk = |second: u32| {
            let mut sys = Rp2350System::new();
            start_clk_hstx(&mut sys, 1);
            park_core0_b_dot(&mut sys);
            sysbus_write32(&mut sys, hstx_bit(0), 0);
            sysbus_write32(&mut sys, HSTX_FIFO_WR, 0);
            sysbus_write32(&mut sys, HSTX_FIFO_WR, second);
            sysbus_write32(&mut sys, HSTX_CSR, hstx_csr(true, 0, 1));
            assert!(sys.step_one());
            let mut rec = crate::snapshot::SnapshotRecorder::new();
            rec.capture(&sys, "hstx");
            rec.all()[0].hstx
        };
        let (a, b) = (mk(0x10), mk(0x20));
        assert_eq!(
            (a.csr, a.fifo_stat, a.expander),
            (b.csr, b.fifo_stat, b.expander)
        );
        assert_eq!((a.pad_p, a.pad_n), (b.pad_p, b.pad_n));
        assert_ne!(a, b, "queued FIFO word differs");
    }

    // ----- SysTick / NMI / NMI_MASK / IACCVIOL -----------

    use crate::systick::{SYST_CSR, SYST_CVR, SYST_RVR, csr as systick_csr};

    const F3_VTOR: u32 = 0x2000_2000;
    const F3_HANDLER: u32 = 0x2000_1800;

    /// `B .` thread loop at 0x2000_0000, vector table at `F3_VTOR` with
    /// every system handler (2..=15) and IRQ0 pointing at a `BX LR`
    /// handler at `F3_HANDLER`.
    fn f3_boot() -> Rp2350System {
        let mut sys = Rp2350System::new();
        install_idle_b_dot_loop(&mut sys);
        sys.bus.sram_mut().load(F3_HANDLER, &[0x70, 0x47]); // bx lr
        for n in 2..=16u32 {
            sys.bus
                .sram_mut()
                .load(F3_VTOR + 4 * n, &(F3_HANDLER | 1).to_le_bytes());
        }
        sys.scs0.write(0xD08, F3_VTOR);
        sys
    }

    #[test]
    fn exception_entry_and_return_set_local_wfe_event_register() {
        for core in [0, 1] {
            let mut sys = f3_boot();
            let pc = 0x2000_0000 + core as u32 * 0x100;
            sys.bus
                .sram_mut()
                .load(pc, &[0, 0xdf, 0x20, 0xbf, 0x20, 0xbf]);
            sys.bus
                .sram_mut()
                .load(F3_HANDLER, &[0x20, 0xbf, 0x70, 0x47]);
            if core == 1 {
                sys.launch_core1(pc | 1, 0x2007_0000, F3_VTOR);
            }
            for (active, event, sleeping) in [
                (11, true, false),
                (11, false, false),
                (0, true, false),
                (0, false, false),
                (0, false, true),
            ] {
                assert!(sys.step_one(), "{:?}", sys.halt_reason());
                let scs = if core == 0 { &sys.scs0 } else { &sys.scs1 };
                assert_eq!(scs.vectactive(), active);
                assert_eq!(sys.event_register(core), event);
                assert_eq!(sys.is_wfe_sleeping(core), sleeping);
                assert!(!sys.event_register(1 - core));
            }
        }
    }

    #[test]
    fn sync_fault_sets_local_wfe_event_register() {
        let mut sys = f3_boot();
        sys.bus
            .sram_mut()
            .load(0x2000_0000, &0xde00u16.to_le_bytes());
        assert!(sys.step_one());
        assert_eq!(sys.scs0.vectactive(), 3);
        assert_eq!(
            [sys.event_register(0), sys.event_register(1)],
            [true, false]
        );
    }

    #[test]
    fn lazy_fp_fault_sets_wfe_event_register_only_on_entry() {
        use crate::scs::fpccr;
        use crate::sysexc::security::Preserve;
        for (ready, enabled) in [(true, true), (true, false), (false, true)] {
            let mut sys = f3_boot();
            sys.scs0.write(0xd88, 0);
            if enabled {
                sys.scs0.write(0xd24, 1 << 18);
            }
            sys.scs0.activate_lazy_fp(
                0x2000_1000,
                fpccr::HFRDY | if ready { fpccr::UFRDY } else { 0 },
            );
            let outcome = sys.with_secure_core(0, |core| core.preserve_fp_state());
            assert!(!sys.event_register(0) && !sys.event_register(1));
            sys.check_pending_irqs::<0>();
            let expected = match (ready, enabled) {
                (false, _) => 3,
                (true, true) => 6,
                (true, false) => 0,
            };
            // A disabled fault is pended and the FP instruction goes on.
            let after = if expected == 0 {
                Preserve::Done
            } else {
                Preserve::Terminated
            };
            assert_eq!(outcome, Some(after));
            assert_eq!(sys.scs0.vectactive(), expected);
            assert_eq!(
                [sys.event_register(0), sys.event_register(1)],
                [expected != 0, false]
            );
        }
    }

    fn f3_state(sys: &Rp2350System) -> &crate::cpu::CpuState {
        let CpuCore::Arm(state) = &sys.core0 else {
            unreachable!()
        };
        state
    }

    #[test]
    fn decode_mmio_eppb_window() {
        assert_eq!(decode_mmio(0xE008_0000), MmioRegion::Eppb { offset: 0 });
        assert_eq!(decode_mmio(0xE008_0004), MmioRegion::Eppb { offset: 4 });
        assert_eq!(decode_mmio(0xE007_FFFC), MmioRegion::Ppb);
        assert_eq!(decode_mmio(0xE008_1000), MmioRegion::Ppb);
    }

    #[test]
    fn systick_exception_fires_at_the_exact_tick_and_periodically() {
        let mut sys = f3_boot();
        sysbus_write32(&mut sys, 0xE000_E000 + SYST_RVR, 9);
        sysbus_write32(&mut sys, 0xE000_E000 + SYST_CVR, 0);
        sysbus_write32(
            &mut sys,
            0xE000_E000 + SYST_CSR,
            systick_csr::ENABLE | systick_csr::TICKINT | systick_csr::CLKSOURCE,
        );
        let mut entries = Vec::new();
        for _ in 0..35 {
            let before = sys.scs0.vectactive();
            assert!(sys.step_one(), "{:?}", sys.halt_reason());
            if before != 15 && sys.scs0.vectactive() == 15 {
                entries.push(sys.current_tick.0);
            }
        }
        assert_eq!(entries, vec![10, 20, 30], "one entry per 10 ticks");
        assert_eq!(f3_state(&sys).mode(), ExecMode::Thread);
        assert!(!sys.scs0.pendst_set());
    }

    #[test]
    fn systick_countflag_and_counter_via_the_bus() {
        let mut sys = f3_boot();
        sysbus_write32(&mut sys, 0xE000_E000 + SYST_RVR, 4);
        sysbus_write32(
            &mut sys,
            0xE000_E000 + SYST_CSR,
            systick_csr::ENABLE | systick_csr::CLKSOURCE,
        );
        for _ in 0..3 {
            assert!(sys.step_one());
        }
        // tick 3: reloaded to 4 at tick 1 -> 2.
        assert_eq!(sysbus_read32(&mut sys, 0xE000_E000 + SYST_CVR), 2);
        for _ in 0..3 {
            assert!(sys.step_one());
        }
        let v = sysbus_read32(&mut sys, 0xE000_E000 + SYST_CSR);
        assert_ne!(v & systick_csr::COUNTFLAG, 0, "counted to 0 at tick 5");
        let v = sysbus_read32(&mut sys, 0xE000_E000 + SYST_CSR);
        assert_eq!(v & systick_csr::COUNTFLAG, 0, "cleared by the read");
        assert!(!sys.scs0.pendst_set(), "TICKINT = 0: no exception");
        assert_eq!(sys.scs0.vectactive(), 0);
    }

    #[test]
    fn systick_external_reference_is_a_1us_timebase() {
        let mut sys = f3_boot();
        sysbus_write32(&mut sys, 0xE000_E000 + SYST_RVR, 1);
        sysbus_write32(
            &mut sys,
            0xE000_E000 + SYST_CSR,
            systick_csr::ENABLE | systick_csr::TICKINT,
        );
        let mut first = None;
        for _ in 0..400 {
            assert!(sys.step_one());
            if first.is_none() && sys.scs0.vectactive() == 15 {
                first = Some(sys.current_tick.0);
            }
        }
        // Edges at 150 (reload) and 300 (1 -> 0).
        assert_eq!(first, Some(300));
    }

    #[test]
    fn masked_systick_wakes_wfe_only_with_sevonpend() {
        for sev in [false, true] {
            let mut sys = f3_boot();
            if sev {
                sys.scs0.write(0xd10, crate::scs::scr::SEVONPEND);
            }
            if let CpuCore::Arm(state) = &mut sys.core0 {
                state.primask = true;
            }
            sysbus_write32(&mut sys, 0xE000_E000 + SYST_RVR, 4);
            sysbus_write32(
                &mut sys,
                0xE000_E000 + SYST_CSR,
                systick_csr::ENABLE | systick_csr::TICKINT | systick_csr::CLKSOURCE,
            );
            sys.wfe_sleeping[0] = true;
            for _ in 0..4 {
                assert!(sys.step_one());
                assert!(sys.wfe_sleeping[0], "asleep until SysTick pends");
            }
            assert!(sys.step_one());
            assert_eq!(sys.wfe_sleeping[0], !sev);
            assert_eq!(sys.event_register(0), sev);
            assert!(sys.scs0.pendst_set(), "PRIMASK blocks dispatch");
            assert_eq!(sys.scs0.vectactive(), 0);
        }
    }

    #[test]
    fn icsr_pendnmiset_store_takes_nmi_under_primask() {
        let mut sys = f3_boot();
        if let CpuCore::Arm(state) = &mut sys.core0 {
            state.primask = true;
        }
        sysbus_write32(&mut sys, 0xE000_ED04, 1 << 31);
        assert_ne!(sysbus_read32(&mut sys, 0xE000_ED04) & (1 << 31), 0);
        assert!(sys.step_one());
        assert_eq!(sys.scs0.vectactive(), 2);
        assert_eq!(f3_state(&sys).pc(), F3_HANDLER);
        assert_eq!(sysbus_read32(&mut sys, 0xE000_ED04) & (1 << 31), 0);
        assert_ne!(sysbus_read32(&mut sys, 0xE000_ED24) & (1 << 5), 0, "NMIACT");
    }

    #[test]
    fn nmi_mask_routes_a_timer_irq_to_nmi() {
        let mut sys = f3_boot();
        sysbus_write32(&mut sys, 0xE008_0000, 1); // NMI_MASK0: IRQ0
        assert_eq!(sysbus_read32(&mut sys, 0xE008_0000), 1);
        if let CpuCore::Arm(state) = &mut sys.core0 {
            state.primask = true;
        }
        // TIMER0 alarm 0 at 1 us, INTE0; IRQ0 not even enabled in the NVIC.
        sys.periph.timer0.write(Tick(0), 0x040, 0x01);
        sys.periph.timer0.write(Tick(0), 0x010, 1);
        let mut taken = None;
        for _ in 0..200 {
            assert!(sys.step_one(), "{:?}", sys.halt_reason());
            if sys.scs0.vectactive() == 2 {
                taken = Some(sys.current_tick.0);
                break;
            }
        }
        assert!(taken.is_some(), "routed IRQ must be taken as NMI");
        assert!(sys.nvic0.is_pending(0), "the IRQ also pends in the NVIC");
        assert_eq!(sys.nvic0.active_word(0), 0);
    }

    #[test]
    fn nmi_mask_source_cleared_in_the_handler_is_taken_once() {
        let mut sys = f3_boot();
        const NMI_H: u32 = 0x2000_1900;
        sys.bus.sram_mut().load(NMI_H, &[0x00, 0xBF, 0x70, 0x47]); // nop; bx lr
        sys.bus
            .sram_mut()
            .load(F3_VTOR + 8, &(NMI_H | 1).to_le_bytes());
        sysbus_write32(&mut sys, 0xE008_0000, 1); // NMI_MASK0: IRQ0
        sys.periph.timer0.write(Tick(0), 0x040, 0x01);
        sys.periph.timer0.write(Tick(0), 0x010, 1);
        let mut entries = 0;
        let mut ticks_in_nmi = 0;
        for _ in 0..400 {
            assert!(sys.step_one(), "{:?}", sys.halt_reason());
            if f3_state(&sys).reg.pc() == NMI_H {
                entries += 1;
            }
            if sys.scs0.vectactive() == 2 {
                ticks_in_nmi += 1;
                if ticks_in_nmi == 2 {
                    // The handler clears the alarm (INTR W1C) mid-way; the
                    // source was re-sampled while NMI was active.
                    let t = sys.current_tick;
                    sys.periph.timer0.write(t, 0x03C, 1);
                }
            }
        }
        assert_eq!(entries, 1, "no spurious NMI re-entry");
        assert!(!sys.scs0.nmi_pending());
        assert_eq!(sys.scs0.vectactive(), 0);
    }

    #[test]
    fn nmi_mask_source_still_asserted_after_return_re_enters() {
        let mut sys = f3_boot();
        sysbus_write32(&mut sys, 0xE008_0000, 1); // NMI_MASK0: IRQ0
        sys.periph.timer0.write(Tick(0), 0x040, 0x01);
        sys.periph.timer0.write(Tick(0), 0x010, 1);
        let mut entries = 0;
        for _ in 0..400 {
            assert!(sys.step_one(), "{:?}", sys.halt_reason());
            // Return + re-entry can happen within one tick, so count
            // arrivals at the handler rather than VECTACTIVE edges.
            if sys.scs0.vectactive() == 2 && f3_state(&sys).reg.pc() == F3_HANDLER {
                entries += 1;
            }
        }
        // Level source never cleared: NMI is taken again after each return.
        assert!(entries > 1, "entries = {entries}");
    }

    /// Core 1 programs its own SysTick through its SystemBus (the SCS is
    /// core-local): entries every RVR + 1 ticks on core 1, core 0's
    /// SysTick untouched.
    #[test]
    fn core1_systick_is_per_core() {
        let mut sys = f3_boot();
        const C1: u32 = 0x2000_0100;
        let code: [u16; 8] = [
            0x4803, // ldr r0, [pc, #12]   (-> 0x2000_0110)
            0x2109, // movs r1, #9
            0x6041, // str r1, [r0, #4]    SYST_RVR
            0x2107, // movs r1, #7
            0x6001, // str r1, [r0]        SYST_CSR = ENABLE|TICKINT|CLKSOURCE
            0xE7FE, // b .
            0xBF00, 0xBF00,
        ];
        let bytes: Vec<u8> = code.iter().flat_map(|h| h.to_le_bytes()).collect();
        sys.bus.sram_mut().load(C1, &bytes);
        sys.bus
            .sram_mut()
            .load(C1 + 0x10, &0xE000_E010u32.to_le_bytes());
        sys.launch_core1(C1 | 1, 0x2007_0000, F3_VTOR);
        let mut enabled_at = None;
        let mut entries = Vec::new();
        for _ in 0..40 {
            let before = sys.scs1.vectactive();
            let store_tick = sys.current_tick.0;
            assert!(sys.step_one(), "{:?}", sys.halt_reason());
            if enabled_at.is_none() && sys.scs1.read(SYST_CSR) & systick_csr::ENABLE != 0 {
                enabled_at = Some(store_tick);
            }
            if before != 15 && sys.scs1.vectactive() == 15 {
                entries.push(sys.current_tick.0);
            }
            assert_eq!(sys.scs0.vectactive(), 0, "core 0 never takes SysTick");
        }
        let t0 = enabled_at.expect("core 1 enabled its SysTick");
        assert_eq!(entries, vec![t0 + 10, t0 + 20, t0 + 30]);
        assert_eq!(sys.scs1.read(SYST_RVR), 9);
        assert_eq!(sys.scs0.read(SYST_CSR), 0);
        assert_eq!(sys.scs0.read(SYST_RVR), 0);
        assert_eq!(sys.scs0.systick.next_fire(), crate::systick::NEVER);
        assert!(!sys.scs0.pendst_set());
    }

    #[test]
    fn execute_never_fetch_is_memmanage_iaccviol() {
        for (target, xn) in [
            (0x4000_0000u32, true),
            (0x5FFF_FFF0, true),
            (0xA000_0000, true),
            (0xD000_0000, true),
            (0xE000_ED00, true),
            (0xFFFF_FFF0, true),
            (0x6000_0000, false),
        ] {
            let mut sys = f3_boot();
            sys.scs0.write(0xD24, crate::scs::shcsr::MEMFAULTENA);
            if let CpuCore::Arm(state) = &mut sys.core0 {
                state.reg.set_pc(target);
            }
            assert!(sys.step_one(), "{target:#x}: {:?}", sys.halt_reason());
            let sp = f3_state(&sys).reg.sp_main();
            if xn {
                assert_eq!(sys.scs0.vectactive(), 4, "{target:#x}");
                assert_eq!(sys.scs0.cfsr(), crate::scs::cfsr::IACCVIOL, "{target:#x}");
                assert_eq!(sys.bus.sram().read32(sp + 24), Some(target));
            } else {
                // Executable but no slave: IBUSERR (BusFault disabled ->
                // HardFault), not IACCVIOL.
                assert_eq!(sys.scs0.cfsr(), crate::scs::cfsr::IBUSERR, "{target:#x}");
            }
        }
    }

    #[test]
    fn execute_never_escalates_and_halts_before_delivery() {
        let mut sys = f3_boot();
        if let CpuCore::Arm(state) = &mut sys.core0 {
            state.reg.set_pc(0xE000_0000);
        }
        assert!(sys.step_one());
        assert_eq!(sys.scs0.vectactive(), 3, "MEMFAULTENA = 0 -> HardFault");
        assert_eq!(sys.scs0.hfsr(), crate::scs::hfsr::FORCED);
        assert_eq!(sys.scs0.mmfar(), 0, "MMARVALID not set, MMFAR untouched");

        let mut sys = f3_boot();
        sys.set_fault_policy(FaultPolicy::HaltBeforeDelivery);
        if let CpuCore::Arm(state) = &mut sys.core0 {
            state.reg.set_pc(0x4000_0000);
        }
        assert!(!sys.step_one());
        assert!(
            sys.halt_reason()
                .unwrap()
                .contains("FetchError(AccessViolation"),
            "{:?}",
            sys.halt_reason()
        );
        assert_eq!(sys.scs0.cfsr(), 0);
    }

    #[test]
    fn lockup_report_carries_fault_status() {
        let mut sys = f3_boot();
        // HardFault handler itself executes from XN space: lockup.
        sys.bus
            .sram_mut()
            .load(F3_VTOR + 12, &0x4000_0001u32.to_le_bytes());
        if let CpuCore::Arm(state) = &mut sys.core0 {
            state.reg.set_pc(0xE000_0000);
        }
        assert!(sys.step_one());
        assert!(!sys.step_one());
        let r = sys.lockup_report().expect("lockup");
        assert_eq!(r.active_exception, 3);
        assert_eq!(r.active_name, "HardFault");
        assert!(r.cause.contains("IACCVIOL"), "{}", r.cause);
        assert_eq!(r.pc, 0x4000_0000);
        assert_eq!(r.cfsr, crate::scs::cfsr::IACCVIOL);
        assert_eq!(r.hfsr, crate::scs::hfsr::FORCED);
        assert_eq!((r.bfar, r.mmfar), (None, None));
    }

    // ----- F3 residual: WFI sleep / ICSR / NMI_MASK line / RCP NMI level ---

    /// `wfi; adds r0, #1; b <wfi>` at 0x2000_0000 (core 0's `f3_boot` PC).
    const WFI_LOOP: [u8; 6] = [0x30, 0xBF, 0x01, 0x30, 0xFC, 0xE7];

    fn f3_state_mut(sys: &mut Rp2350System, core: usize) -> &mut crate::cpu::CpuState {
        let slot = if core == 0 {
            &mut sys.core0
        } else {
            &mut sys.core1
        };
        let CpuCore::Arm(state) = slot else {
            unreachable!()
        };
        state
    }

    fn enable_systick(sys: &mut Rp2350System, rvr: u32) {
        sysbus_write32(sys, 0xE000_E000 + SYST_RVR, rvr);
        sysbus_write32(sys, 0xE000_E000 + SYST_CVR, 0);
        sysbus_write32(
            sys,
            0xE000_E000 + SYST_CSR,
            systick_csr::ENABLE | systick_csr::TICKINT | systick_csr::CLKSOURCE,
        );
    }

    #[test]
    fn wfi_sleeps_until_systick_and_the_handler_runs() {
        let mut sys = f3_boot();
        sys.scs0.eppb_write(8, 1); // Table 371, LIGHT_SLEEP
        sys.bus.sram_mut().load(0x2000_0000, &WFI_LOOP);
        enable_systick(&mut sys, 9);
        assert!(sys.step_one());
        assert!(sys.is_wfi_sleeping(0), "WFI with nothing pending sleeps");
        assert!(!sys.is_wfe_sleeping(0));
        assert_eq!(f3_state(&sys).reg.pc(), 0x2000_0002, "WFI retired");
        let mut entries = Vec::new();
        let mut awake_ticks = 0;
        for _ in 1..35 {
            let before = sys.scs0.vectactive();
            if !sys.is_wfi_sleeping(0) {
                awake_ticks += 1;
            }
            assert!(sys.step_one(), "{:?}", sys.halt_reason());
            if before != 15 && sys.scs0.vectactive() == 15 {
                entries.push(sys.current_tick.0);
            }
        }
        assert_eq!(entries, vec![10, 20, 30], "SysTick timing unchanged");
        // Each wake: bx lr, adds, b, wfi = 4 executed ticks.
        assert_eq!(awake_ticks, 3 * 4);
        assert_eq!(f3_state(&sys).reg.r[0], 3, "one loop pass per wake");
        assert!(sys.is_wfi_sleeping(0));
        assert_eq!(f3_state(&sys).reg.pc(), 0x2000_0002);
    }

    #[test]
    fn wfi_wakes_under_primask_without_taking_the_exception() {
        let mut sys = f3_boot();
        sys.bus.sram_mut().load(0x2000_0000, &WFI_LOOP);
        f3_state_mut(&mut sys, 0).primask = true;
        enable_systick(&mut sys, 9);
        for _ in 0..10 {
            assert!(sys.step_one());
        }
        assert!(sys.scs0.pendst_set());
        assert!(!sys.is_wfi_sleeping(0), "pend at tick 10 is a WFI wakeup");
        assert_eq!(f3_state(&sys).reg.r[0], 0);
        // The pending SysTick stays a wakeup: later WFIs complete at once,
        // one loop pass per 3 ticks, and it is never taken.
        for _ in 0..14 {
            assert!(sys.step_one());
        }
        assert_eq!(f3_state(&sys).reg.r[0], 3);
        assert_eq!(sys.scs0.vectactive(), 0);
    }

    #[test]
    fn wfi_ignores_events_that_wake_wfe() {
        let mut sys = f3_boot();
        sys.bus.sram_mut().load(0x2000_0000, &WFI_LOOP);
        assert!(sys.step_one());
        assert!(sys.is_wfi_sleeping(0));
        sys.signal_event(0); // SEV from the other core / FIFO push
        for _ in 0..20 {
            assert!(sys.step_one());
            assert!(sys.is_wfi_sleeping(0), "events are not WFI wakeups");
        }
        assert_eq!(f3_state(&sys).reg.pc(), 0x2000_0002);
    }

    #[test]
    fn wfi_stays_asleep_for_an_irq_masked_by_basepri_but_wakes_for_nmi() {
        let mut sys = f3_boot();
        sys.bus.sram_mut().load(0x2000_0000, &WFI_LOOP);
        sys.nvic0.write_reg(0x100, 1);
        sys.nvic0.write_reg(0x400, 0x80); // IRQ0 = 8
        f3_state_mut(&mut sys, 0).basepri = 0x40;
        assert!(sys.step_one());
        sys.nvic0.set_pending(0);
        for _ in 0..10 {
            assert!(sys.step_one());
            assert!(sys.is_wfi_sleeping(0), "BASEPRI 4 masks IRQ0 (8)");
        }
        sys.scs0.set_nmi_pending(true);
        assert!(sys.step_one());
        assert!(!sys.is_wfi_sleeping(0));
        assert_eq!(sys.scs0.vectactive(), 2, "NMI taken from WFI sleep");
    }

    #[test]
    fn wfi_sleep_is_per_core() {
        let mut sys = f3_boot();
        const C1: u32 = 0x2000_0100;
        sys.bus.sram_mut().load(C1, &WFI_LOOP[..4]);
        sys.bus.sram_mut().load(C1 + 4, &[0xFC, 0xE7]); // b C1
        sys.launch_core1(C1 | 1, 0x2007_0000, F3_VTOR);
        sys.nvic1.write_reg(0x100, 1 << 5); // IRQ5 on core 1 only
        sys.bus
            .sram_mut()
            .load(F3_VTOR + 4 * (16 + 5), &(F3_HANDLER | 1).to_le_bytes());
        assert!(sys.step_one());
        assert!(sys.is_wfi_sleeping(1));
        assert!(!sys.is_wfi_sleeping(0), "core 0 keeps running B .");
        // A FIFO push (event) does not wake core 1's WFI.
        sys.dispatch_sio_fifo_write_for_test(0, 0x1234);
        for _ in 0..5 {
            assert!(sys.step_one());
            assert!(sys.is_wfi_sleeping(1));
        }
        sys.nvic1.set_pending(5);
        assert!(sys.step_one());
        assert_eq!(sys.scs1.vectactive(), 21, "core 1 woke and took IRQ5");
        assert_eq!(sys.scs0.vectactive(), 0);
        for _ in 0..9 {
            assert!(sys.step_one());
        }
        assert_eq!(f3_state_mut(&mut sys, 1).reg.r[0], 1);
        assert!(sys.is_wfi_sleeping(1), "back to sleep after one pass");
    }

    #[test]
    fn launch_core1_clears_a_wfi_sleep() {
        let mut sys = f3_boot();
        sys.wfi_sleeping[1] = true;
        sys.launch_core1(0x2000_0001, 0x2007_0000, F3_VTOR);
        assert!(!sys.is_wfi_sleeping(1));
    }

    #[test]
    fn icsr_bus_read_reports_pending_status() {
        let mut sys = f3_boot();
        f3_state_mut(&mut sys, 0).primask = true;
        assert_eq!(sysbus_read32(&mut sys, 0xE000_ED04), 0);
        sysbus_write32(&mut sys, 0xE000_E200, 1 << 3); // ISPR: IRQ3
        let icsr = sysbus_read32(&mut sys, 0xE000_ED04);
        assert_eq!(
            icsr,
            crate::scs::icsr::ISRPENDING,
            "disabled: no VECTPENDING"
        );
        sysbus_write32(&mut sys, 0xE000_E100, 1 << 3); // ISER: IRQ3
        let icsr = sysbus_read32(&mut sys, 0xE000_ED04);
        assert_eq!(icsr, crate::scs::icsr::ISRPENDING | (19 << 12));
    }

    #[test]
    fn nmi_mask_ignores_a_software_ispr_pend() {
        let mut sys = f3_boot();
        sysbus_write32(&mut sys, 0xE008_0000, 1); // NMI_MASK0: IRQ0
        sysbus_write32(&mut sys, 0xE000_E200, 1); // ISPR: IRQ0
        for _ in 0..5 {
            assert!(sys.step_one());
        }
        assert!(!sys.scs0.nmi_pending());
        assert_eq!(sys.scs0.vectactive(), 0, "only the IRQ line routes to NMI");
        assert!(sys.nvic0.is_pending(0));
    }

    #[test]
    fn nmi_mask_routed_irq_still_reaches_the_nvic() {
        let mut sys = f3_boot();
        sysbus_write32(&mut sys, 0xE008_0000, 1); // NMI_MASK0: IRQ0
        sys.nvic0.write_reg(0x100, 1); // IRQ0 also enabled in the NVIC
        sys.periph.timer0.write(Tick(0), 0x040, 0x01);
        sys.periph.timer0.write(Tick(0), 0x010, 1);
        let mut order = Vec::new();
        for _ in 0..400 {
            let before = sys.scs0.vectactive();
            assert!(sys.step_one(), "{:?}", sys.halt_reason());
            let now = sys.scs0.vectactive();
            if now != before && now != 0 && order.last() != Some(&now) {
                order.push(now);
            }
            if now == 2 && sys.periph.timer0.read(sys.current_tick, 0x03C) != 0 {
                // NMI handler acknowledges the alarm (INTR W1C).
                let t = sys.current_tick;
                sys.periph.timer0.write(t, 0x03C, 1);
            }
        }
        assert_eq!(order, vec![2, 16], "NMI first, then the same IRQ via NVIC");
        assert_eq!(sys.scs0.vectactive(), 0);
    }

    /// Each raw IRQ line the settle phase records (TIMER1 alarms, DMA
    /// INTS, the core's SIO FIFO VLD) reaches the NMI_MASK routing, not
    /// only TIMER0. None of the IRQs is enabled in the NVIC: the NMI comes
    /// from the line alone, while the NVIC bit still pends.
    #[test]
    fn nmi_mask_routes_timer1_dma_and_sio_fifo_lines() {
        type Source = fn(&mut Rp2350System);
        let cases: [(u8, &str, Source); 3] = [
            (4, "TIMER1 alarm 0", |sys| {
                sys.periph.timer1.write(Tick(0), 0x040, 0x01);
                sys.periph.timer1.write(Tick(0), 0x010, 1);
            }),
            (10, "DMA_IRQ_0", |sys| {
                sys.dma.write_reg(0x404, 1, WriteKind::Normal); // INTE0
                sys.dma.write_reg(0x408, 1, WriteKind::Normal); // INTF0
            }),
            (SIO_IRQ_FIFO, "SIO FIFO (core 0 RX)", |sys| {
                sys.dispatch_sio_fifo_write_for_test(1, 0x55);
            }),
        ];
        for (irq, name, source) in cases {
            let mut sys = f3_boot();
            sysbus_write32(&mut sys, 0xE008_0000, 1 << irq); // NMI_MASK0
            source(&mut sys);
            let mut taken = false;
            for _ in 0..400 {
                assert!(sys.step_one(), "{name}: {:?}", sys.halt_reason());
                taken |= sys.scs0.vectactive() == 2;
            }
            assert!(taken, "{name}: routed IRQ {irq} must be taken as NMI");
            assert!(sys.nvic0.is_pending(irq), "{name}: NVIC bit also pends");
            assert_eq!(sys.nvic0.active_word(0), 0, "{name}: not dispatched");
            // Without the NMI_MASK bit the same line is never an NMI.
            let mut sys = f3_boot();
            source(&mut sys);
            for _ in 0..400 {
                assert!(sys.step_one());
                assert_ne!(sys.scs0.vectactive(), 2, "{name}: unrouted");
            }
        }
    }

    /// A routed level line behaves like the RCP NMI: while the source stays
    /// asserted NMI is re-entered after every return, even though the
    /// handler writes ICSR.PENDNMICLR before returning; once the source is
    /// acknowledged the entries stop.
    #[test]
    fn nmi_mask_routed_level_re_enters_until_the_source_is_cleared() {
        let mut sys = f3_boot();
        // NMI handler: ldr r0, =ICSR ; ldr r1, =PENDNMICLR ; str r1, [r0] ;
        // bx lr ; .word ICSR ; .word PENDNMICLR
        const NMI_H: u32 = 0x2000_0400;
        let words: [u16; 8] = [
            0x4801, 0x4902, 0x6001, 0x4770, 0xED04, 0xE000, 0x0000, 0x4000,
        ];
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        sys.bus.sram_mut().load(NMI_H, &bytes);
        sys.bus
            .sram_mut()
            .load(F3_VTOR + 4 * 2, &(NMI_H | 1).to_le_bytes());
        sysbus_write32(&mut sys, 0xE008_0000, 1); // NMI_MASK0: IRQ0
        sys.periph.timer0.write(Tick(0), 0x040, 0x01);
        sys.periph.timer0.write(Tick(0), 0x010, 1);
        let mut entries = 0;
        for _ in 0..300 {
            let before = f3_state(&sys).reg.pc();
            assert!(sys.step_one(), "{:?}", sys.halt_reason());
            if before != NMI_H && f3_state(&sys).reg.pc() == NMI_H {
                entries += 1;
            }
        }
        assert!(
            entries >= 5,
            "level re-enters despite PENDNMICLR: {entries}"
        );
        // Acknowledge the alarm (INTR W1C): the current NMI returns and no
        // further entry follows.
        let t = sys.current_tick;
        sys.periph.timer0.write(t, 0x03C, 1);
        for _ in 0..6 {
            assert!(sys.step_one());
        }
        assert_eq!(sys.scs0.vectactive(), 0);
        for _ in 0..50 {
            assert!(sys.step_one());
            assert_eq!(sys.scs0.vectactive(), 0, "source cleared: no NMI");
            assert!(!sys.scs0.nmi_pending());
        }
    }

    /// Both cores in WFI: virtual time keeps advancing, and a TIMER0 alarm
    /// enabled in both NVICs wakes both on the alarm tick and both take it.
    #[test]
    fn wfi_on_both_cores_wakes_both_on_the_shared_timer_irq() {
        let mut sys = f3_boot();
        sys.bus.sram_mut().load(0x2000_0000, &WFI_LOOP);
        const C1: u32 = 0x2000_0100;
        sys.bus.sram_mut().load(C1, &WFI_LOOP[..4]);
        sys.bus.sram_mut().load(C1 + 4, &[0xFC, 0xE7]); // b C1
        sys.launch_core1(C1 | 1, 0x2007_0000, F3_VTOR);
        sys.nvic0.write_reg(0x100, 1);
        sys.nvic1.write_reg(0x100, 1);
        sys.periph.timer0.write(Tick(0), 0x040, 0x01);
        sys.periph.timer0.write(Tick(0), 0x010, 2); // 2 us = tick 300
        assert!(sys.step_one());
        assert!(sys.is_wfi_sleeping(0) && sys.is_wfi_sleeping(1));
        while sys.current_tick.0 < 299 {
            assert!(sys.step_one());
            assert!(sys.is_wfi_sleeping(0) && sys.is_wfi_sleeping(1));
        }
        assert_eq!(sys.current_tick.0, 299, "time advances while both sleep");
        assert!(sys.step_one());
        assert_eq!(sys.current_tick.0, 300);
        assert!(!sys.is_wfi_sleeping(0) && !sys.is_wfi_sleeping(1));
        assert_eq!(sys.scs0.vectactive(), 16, "core 0 took IRQ0 at 300");
        assert_eq!(sys.scs1.vectactive(), 16, "core 1 took IRQ0 at 300");
    }

    /// A DMA IRQ wakes a WFI-sleeping core and is taken on the same tick.
    #[test]
    fn dma_irq_wakes_wfi() {
        let mut sys = f3_boot();
        sys.bus.sram_mut().load(0x2000_0000, &WFI_LOOP);
        sys.bus
            .sram_mut()
            .load(F3_VTOR + 4 * (16 + 10), &(F3_HANDLER | 1).to_le_bytes());
        sys.nvic0.write_reg(0x100, 1 << 10);
        for _ in 0..20 {
            assert!(sys.step_one());
            assert!(sys.is_wfi_sleeping(0));
        }
        sys.dma.write_reg(0x404, 1, WriteKind::Normal); // INTE0
        sys.dma.write_reg(0x408, 1, WriteKind::Normal); // INTF0
        assert!(sys.step_one());
        assert!(!sys.is_wfi_sleeping(0));
        assert_eq!(sys.scs0.vectactive(), 26, "DMA_IRQ_0 taken from WFI");
    }

    /// WFI with PRIMASK = 1: a TIMER0 alarm wakes the core on its tick
    /// without taking the IRQ; CPSIE then lets it in right away.
    #[test]
    fn wfi_under_primask_takes_the_irq_right_after_cpsie() {
        let mut sys = f3_boot();
        // wfi ; nop ; nop ; cpsie i ; b .
        sys.bus.sram_mut().load(
            0x2000_0000,
            &[0x30, 0xBF, 0x00, 0xBF, 0x00, 0xBF, 0x62, 0xB6, 0xFE, 0xE7],
        );
        f3_state_mut(&mut sys, 0).primask = true;
        sys.nvic0.write_reg(0x100, 1);
        sys.periph.timer0.write(Tick(0), 0x040, 0x01);
        sys.periph.timer0.write(Tick(0), 0x010, 3); // tick 450
        let mut wake = None;
        let mut entry = None;
        while entry.is_none() {
            let sleeping = sys.is_wfi_sleeping(0);
            assert!(sys.step_one());
            if sleeping && !sys.is_wfi_sleeping(0) {
                wake = Some(sys.current_tick.0);
                assert_eq!(sys.scs0.vectactive(), 0, "PRIMASK: not taken");
            }
            if sys.scs0.vectactive() == 16 {
                entry = Some(sys.current_tick.0);
            }
            assert!(sys.current_tick.0 < 1000);
        }
        assert_eq!(wake, Some(450));
        assert_eq!(
            entry,
            Some(458),
            "Table 371 restart, nop, nop, cpsie i, then IRQ0"
        );
        let sp = f3_state(&sys).reg.sp_main();
        assert_eq!(sys.bus.sram().read32(sp + 24), Some(0x2000_0008));
    }

    #[test]
    fn wide_wfi_also_sleeps() {
        let mut sys = f3_boot();
        // wfi.w ; b .
        sys.bus
            .sram_mut()
            .load(0x2000_0000, &[0xAF, 0xF3, 0x03, 0x80, 0xFE, 0xE7]);
        assert!(sys.step_one());
        assert!(sys.is_wfi_sleeping(0));
        assert_eq!(f3_state(&sys).reg.pc(), 0x2000_0004);
    }

    // ---- Decode cache (`crate::cpu::decode_cache`) ----
    //
    // The cache is tagged by the fetched encoding, so no write path has an
    // invalidation hook: every test below rewrites code the core has
    // already executed (and cached) and checks the new encoding runs.

    /// Code at `DC_CODE`, core0 parked on it with a valid stack.
    const DC_CODE: u32 = 0x2000_0000;

    fn dc_boot(code: &[u16]) -> Rp2350System {
        let mut sys = Rp2350System::new();
        dc_load(&mut sys, DC_CODE, code);
        let state = f3_state_mut(&mut sys, 0);
        state.reg.set_pc(DC_CODE);
        state.reg.set_sp_main(0x2008_0000);
        sys
    }

    fn dc_load(sys: &mut Rp2350System, addr: u32, code: &[u16]) {
        let bytes: Vec<u8> = code.iter().flat_map(|h| h.to_le_bytes()).collect();
        sys.bus.sram_mut().load(addr, &bytes);
    }

    fn dc_step(sys: &mut Rp2350System, n: usize) {
        for _ in 0..n {
            assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
        }
    }

    // RP2350 §3.2.1, Table 371. SEV wakes the peer before its processor clock restarts.
    #[test]
    fn peer_restart_matches_steps_inside_windows() {
        let make = || {
            let mut sys = dc_boot(&[0xbf20, 0x3001, 0xe7fc]);
            dc_load(
                &mut sys,
                DC_CODE + 256,
                &[0x3101, 0xbf00, 0xbf00, 0xbf40, 0xe7fa],
            );
            sys.launch_core1(DC_CODE + 257, 0x2007_0000, DC_CODE);
            sys
        };
        let mut a = make();
        let mut b = make();
        let mut seed = 84u32;
        for i in 0..48 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let end = Tick(a.current_tick.0 + if i == 0 { 6 } else { 1 + u64::from(seed % 47) });
            while a.current_tick < end {
                assert!(a.step_one());
            }
            b.run_until(end);
            compare_execution(&a, &b);
            assert_eq!(
                a.periph.sysctrl.clocks.restart(0),
                b.periph.sysctrl.clocks.restart(0)
            );
            if i == 0 {
                assert_eq!(a.periph.sysctrl.clocks.restart(0), 3);
                b = b.fork().unwrap();
            }
        }
    }

    // RP2350 §2.1.1, SRAM arbitration. Table 371, SLEEPCTRL.
    #[test]
    fn sram_windows_across_sleep_and_restore() {
        let make = || {
            // Store and reload between wakeups. Keep each stretch long enough for a block.
            let mut code = [0x3001, 0x6008, 0x680a].repeat(32);
            code.extend([0xbf20, 0xe79d]);
            let mut sys = dc_boot(&code);
            f3_state_mut(&mut sys, 0).reg.r[1] = 0x2000_0400;
            sys
        };
        let mut a = make();
        let mut b = make();
        let mut seed = 37u32;
        let mut wakes = 0;
        for _ in 0..64 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let end = Tick(a.current_tick.0 + 1 + u64::from(seed % 93));
            while a.current_tick < end {
                assert!(a.step_one());
            }
            b.run_until(end);
            assert_eq!(b.current_tick, end);
            compare_execution(&a, &b);
            if a.is_wfe_sleeping(0) {
                wakes += 1;
                for sys in [&mut a, &mut b] {
                    sys.signal_event(0);
                }
                dc_step(&mut a, 2);
                b.run_until(a.current_tick);
                if wakes == 1 {
                    b = b.fork().unwrap();
                }
            }
        }
        assert!(wakes > 4);
    }

    // RP2350 §12.15.4, PERFCTR_EN. Stores change counting for the following transfers.
    #[test]
    fn busctrl_switches_inside_windows_across_restore() {
        use mimop::state::SaveState;
        let make = || {
            // Enable, read SRAM, disable, read SRAM, repeat.
            let code = [0x3401, 0x6008, 0x681d, 0x3401, 0x600a, 0x681e, 0xe7f8];
            let mut sys = dc_boot(&code);
            let r = &mut f3_state_mut(&mut sys, 0).reg.r;
            r[0] = 1;
            r[1] = 0x4006_8008;
            r[2] = 0;
            r[3] = 0x2000_0000;
            sys
        };
        let mut reference = make();
        let mut batch = make();
        let mut seed = 91u32;
        for i in 0..32 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let end =
                Tick(reference.current_tick.0 + if i == 0 { 3 } else { 1 + u64::from(seed % 41) });
            while reference.current_tick < end {
                assert!(reference.step_one());
            }
            batch.run_until(end);
            assert_eq!(batch.current_tick, end);
            assert_eq!(
                batch.periph.sysctrl.busctrl,
                reference.periph.sysctrl.busctrl
            );
            assert_eq!(
                batch.periph.sysctrl.busctrl.active(),
                (2..5).contains(&(end.0 % 7))
            );
            compare_execution(&batch, &reference);
            if i == 0 || i == 16 {
                let saved = batch.save_state().unwrap();
                batch = make();
                batch.restore_state(&saved).unwrap();
            }
        }
    }

    #[test]
    fn decode_cache_cpu_store_over_executed_code_runs_the_new_encoding() {
        // X: movs r0, #1 ; strh r2, [r1] ; b X   (r1 = X, r2 = movs r0, #2)
        let mut sys = dc_boot(&[0x2001, 0x800A, 0xE7FC]);
        let state = f3_state_mut(&mut sys, 0);
        state.reg.r[1] = DC_CODE;
        state.reg.r[2] = 0x2002;
        dc_step(&mut sys, 1);
        assert_eq!(f3_state(&sys).reg.r[0], 1);
        dc_step(&mut sys, 3); // strh, b, then X again
        assert_eq!(f3_state(&sys).reg.r[0], 2, "the stored encoding ran");
    }

    #[test]
    fn decode_cache_host_writes_over_executed_code_run_the_new_encoding() {
        // X: movs r0, #1 ; b X
        let mut sys = dc_boot(&[0x2001, 0xE7FD]);
        dc_step(&mut sys, 2);
        assert_eq!(f3_state(&sys).reg.r[0], 1);
        // Direct write to the public bus (no system hook at all).
        dc_load(&mut sys, DC_CODE, &[0x2003]);
        dc_step(&mut sys, 2);
        assert_eq!(f3_state(&sys).reg.r[0], 3);
        // Debugger / RTT host write.
        assert_eq!(sys.write_memory(DC_CODE, &0x2004u16.to_le_bytes()), 2);
        dc_step(&mut sys, 2);
        assert_eq!(f3_state(&sys).reg.r[0], 4);
    }

    #[test]
    fn injected_sram_code_matches_step_and_run_until() {
        let mut step = dc_boot(&[0x2001, 0xE7FD]);
        let mut batch = dc_boot(&[0x2001, 0xE7FD]);
        dc_step(&mut step, 2);
        dc_step(&mut batch, 2);
        for sys in [&mut step, &mut batch] {
            sys.inject_sram_xor(u64::from(DC_CODE), 2).unwrap();
        }
        dc_step(&mut step, 4);
        batch.run_until(step.current_tick());
        assert_eq!(f3_state(&step).reg.r[0], 3);
        assert_eq!(f3_state(&batch).reg.r[0], 3);
        assert_eq!(f3_state(&step).reg.pc(), f3_state(&batch).reg.pc());
    }

    #[test]
    fn injected_data_is_seen_by_next_load() {
        let mut sys = dc_boot(&[0x6808, 0xE7FD]);
        let data = DC_CODE + 0x100;
        f3_state_mut(&mut sys, 0).reg.r[1] = data;
        dc_step(&mut sys, 2);
        sys.inject_sram_xor(u64::from(data), 0x7b).unwrap();
        dc_step(&mut sys, 1);
        assert_eq!(f3_state(&sys).reg.r[0], 0x7b);
    }

    #[test]
    fn decode_cache_dma_write_over_executed_code_runs_the_new_encoding() {
        // X: movs r0, #1 ; b X
        let mut sys = dc_boot(&[0x2001, 0xE7FD]);
        dc_step(&mut sys, 2);
        assert_eq!(f3_state(&sys).reg.r[0], 1);
        let src = 0x2000_3000;
        dc_load(&mut sys, src, &[0x2009]); // movs r0, #9
        program_ch0_m2m(
            &mut sys,
            src,
            DC_CODE,
            1,
            CTRL_EN | CTRL_DATA_SIZE_HALF | CTRL_TREQ_UNPACED | CTRL_IRQ_QUIET,
        );
        dc_step(&mut sys, 4);
        assert!(!sys.dma.has_active_channels(), "DMA done");
        assert_eq!(sys.bus.sram().read16(DC_CODE), Some(0x2009));
        assert_eq!(f3_state(&sys).reg.r[0], 9, "the DMA-written encoding ran");
    }

    #[test]
    fn decode_cache_thumb32_second_halfword_and_width_changes() {
        // X: mov.w r0, #1 (F04F 0001) ; b X
        let mut sys = dc_boot(&[0xF04F, 0x0001, 0xE7FC]);
        dc_step(&mut sys, 2);
        assert_eq!(f3_state(&sys).reg.r[0], 1);
        // Only hw2 changes: mov.w r0, #5.
        dc_load(&mut sys, DC_CODE + 2, &[0x0005]);
        dc_step(&mut sys, 2);
        assert_eq!(f3_state(&sys).reg.r[0], 5);
        // 32-bit -> two 16-bit instructions: movs r0, #7 ; movs r1, #8.
        dc_load(&mut sys, DC_CODE, &[0x2007, 0x2108]);
        dc_step(&mut sys, 2);
        assert_eq!(f3_state(&sys).reg.r[0], 7);
        assert_eq!(f3_state(&sys).reg.r[1], 8);
        assert_eq!(f3_state(&sys).reg.pc(), DC_CODE + 4);
        // 16-bit -> 32-bit again: mov.w r0, #6.
        dc_step(&mut sys, 1); // b X
        dc_load(&mut sys, DC_CODE, &[0xF04F, 0x0006]);
        dc_step(&mut sys, 1);
        assert_eq!(f3_state(&sys).reg.r[0], 6);
        assert_eq!(f3_state(&sys).reg.pc(), DC_CODE + 4);
    }

    #[test]
    fn decode_cache_is_shared_by_both_cores_without_mixing_their_code() {
        // core0 at X: movs r0, #1 ; b X. core1 at Y, which maps to the same
        // cache slots: movs r0, #2 ; b Y. Each core must keep
        // running its own code while they evict each other's entries.
        let y = DC_CODE + 2 * crate::cpu::decode_cache::ENTRIES as u32;
        let mut sys = dc_boot(&[0x2001, 0xE7FD]);
        dc_load(&mut sys, y, &[0x2002, 0xE7FD]);
        sys.launch_core1(y | 1, 0x2007_0000, 0x2000_2000);
        dc_step(&mut sys, 7);
        assert_eq!(f3_state_mut(&mut sys, 0).reg.r[0], 1);
        assert_eq!(f3_state_mut(&mut sys, 1).reg.r[0], 2);
    }

    #[test]
    fn decode_cache_store_by_the_other_core_over_executed_code_runs_the_new_encoding() {
        // core0 at X: movs r0, #1 ; b X (cached). core1 then stores
        // `movs r0, #2` over X: strh r2, [r1] ; b .
        let mut sys = dc_boot(&[0x2001, 0xE7FD]);
        dc_step(&mut sys, 2);
        assert_eq!(f3_state(&sys).reg.r[0], 1);
        let y = 0x2000_0400;
        dc_load(&mut sys, y, &[0x800A, 0xE7FE]);
        sys.launch_core1(y | 1, 0x2007_0000, 0x2000_2000);
        let c1 = f3_state_mut(&mut sys, 1);
        c1.reg.r[1] = DC_CODE;
        c1.reg.r[2] = 0x2002;
        dc_step(&mut sys, 12);
        assert_eq!(sys.bus.sram().read16(DC_CODE), Some(0x2002));
        assert_eq!(
            f3_state(&sys).reg.r[0],
            2,
            "core0 ran the encoding core1 stored"
        );
    }

    #[test]
    fn decode_cache_exception_stacking_over_executed_code_runs_the_new_encoding() {
        // The stack frame of an SVC lands on code core0 already ran:
        //   X:     movs r0, #1 ; b E          (X .. X+0x20 = frame area)
        //   E:     movw r0, #0x2005 ; movt r0, #0x2005 ; svc 0 ; b X
        // with SP = E. Stacking writes r0 = 0x2005_2005 (`movs r0, #5`
        // twice) at X, so after the handler returns, `b X` runs it.
        let x = 0x2000_1000u32;
        let e = x + 0x20;
        let mut sys = f3_boot();
        dc_load(&mut sys, x, &[0x2001, 0xE00D]);
        dc_load(
            &mut sys,
            e,
            &[0xF242, 0x0005, 0xF2C2, 0x0005, 0xDF00, 0xE7E9],
        );
        let state = f3_state_mut(&mut sys, 0);
        state.reg.set_pc(x);
        state.reg.set_sp_main(e);
        dc_step(&mut sys, 1);
        assert_eq!(f3_state(&sys).reg.r[0], 1);
        // b E, movw, movt, svc (+ entry), bx lr (+ return), b X, X.
        for _ in 0..16 {
            dc_step(&mut sys, 1);
            if f3_state(&sys).reg.pc() == x + 2 {
                break;
            }
        }
        assert_eq!(sys.bus.sram().read16(x), Some(0x2005), "frame over X");
        assert_eq!(f3_state(&sys).reg.pc(), x + 2);
        assert_eq!(f3_state(&sys).reg.r[0], 5, "the stacked encoding ran");
    }

    #[test]
    fn decode_cache_is_filled_by_the_executor() {
        // Guards against the executor silently bypassing the cache
        // (perf_decode_cache_thrash only compares miss vs hit).
        let mut sys = dc_boot(&[0x2001, 0xE7FD]);
        dc_step(&mut sys, 2);
        assert_eq!(sys.decode_cache.tag_at(DC_CODE), 0x2001);
        assert_eq!(sys.decode_cache.tag_at(DC_CODE + 2), 0xE7FD);
    }

    /// `SystemBus::fetch16` (fast path for ROM / XIP / SRAM) returns
    /// exactly what `read16` returns, at region boundaries, misaligned
    /// addresses, XIP aliases and unmapped / MMIO addresses.
    #[test]
    fn system_bus_fetch16_matches_read16() {
        let mut sys = Rp2350System::new();
        sys.bus.rom_mut().load(0x7FFE, &[0x34, 0x12]);
        sys.bus.xip_mut().load(0x1000_0000, &[0x78, 0x56]);
        sys.bus.xip_mut().load(0x103F_FFFE, &[0xBC, 0x9A]);
        dc_load(&mut sys, 0x2000_0000, &[0xBF00]);
        dc_load(&mut sys, 0x2008_1FFE, &[0xE7FE]);
        let addrs = [
            0x0000_0000u32,
            0x0000_0001,
            0x0000_7FFE,
            0x0000_8000,
            0x1000_0000,
            0x1000_0001,
            0x103F_FFFE,
            0x1040_0000,
            0x1100_0000,
            0x1200_0000,
            0x1300_0000,
            0x1400_0000,
            0x2000_0000,
            0x2000_0003,
            0x2008_1FFE,
            0x2008_2000,
            0x3000_0000,
            0xD000_0000,
            0xE000_ED00,
            0xFFFF_FFFE,
        ];
        for addr in addrs {
            let mut effects = BusEffects::default();
            let mut sb = SystemBus {
                bus: &mut sys.bus,
                periph: &mut sys.periph,
                dma: &mut sys.dma,
                monitor: &mut sys.global_monitor,
                tick: sys.current_tick,
                local: CoreBusBinding {
                    arm_privileged: Some(true),
                    nvic: &mut sys.nvic0,
                    scs: &mut sys.scs0,
                    irq_mask: crate::nvic::IrqMask::default(),
                    core_id: 0,
                },
                effects: &mut effects,
            };
            let read = sb.read16(&(), addr);
            let fetched = sb.fetch16(&(), addr);
            assert_eq!(fetched, read, "fetch16 vs read16 at {addr:#010x}");
        }
    }

    #[test]
    fn fetch_window_code_bytes_are_live_and_clipped_to_memory() {
        use crate::cpu::fetch_window::{CachedFetchWindow, FetchPolicy};

        let mut sys = Rp2350System::new();
        let ends = [sys.bus.rom(), sys.bus.xip(), sys.bus.sram()]
            .map(|mem| mem.base() + mem.size() as u32);
        let mut effects = BusEffects::default();
        let mut bus = test_bus(&mut sys, &mut effects);
        let mut window = CachedFetchWindow::EMPTY;
        for end in ends {
            let expected = bus.fetch16_fast(&(), end - 2).unwrap().to_le_bytes();
            assert_eq!(
                window.code_bytes(&bus, &(), end - 2, 64),
                Some(&expected[..])
            );
            assert_eq!(window.code_bytes(&bus, &(), end, 64), None);
        }
        let addr = 0x2000_0000;
        bus.write32(&(), addr, 0x1234_5678).unwrap();
        assert_eq!(
            window.code_bytes(&bus, &(), addr, 3),
            Some(&[0x78, 0x56, 0x34][..])
        );
        bus.write16(&(), addr + 2, 0xabcd).unwrap();
        assert_eq!(
            window.code_bytes(&bus, &(), addr, 4),
            Some(&[0x78, 0x56, 0xcd, 0xab][..])
        );
        assert_eq!(window.code_bytes(&bus, &(), addr + 1, 4), None);
        assert_eq!(window.code_bytes(&bus, &(), 0x4000_0000, 4), None);
    }

    #[test]
    fn fetch_window_code_bytes_stop_at_mpu_boundary() {
        use crate::cpu::fetch_window::{CachedFetchWindow, FetchPolicy};

        let mut sys = Rp2350System::new();
        let mut mpu = Mpu::new();
        mpu.write(crate::mpu::reg::MAIR0, 0x44);
        mpu.write(crate::mpu::reg::RBAR, 0x2000_0002);
        mpu.write(crate::mpu::reg::RLAR, 0x2000_0001);
        mpu.write(crate::mpu::reg::CTRL, crate::mpu::ctrl::ENABLE);
        let mut effects = BusEffects::default();
        let bus = MpuCheckedBus::new(test_bus(&mut sys, &mut effects), &mut mpu, true, false);
        let mut window = CachedFetchWindow::EMPTY;
        assert_eq!(
            window.code_bytes(&bus, &(), 0x2000_0006, 64).unwrap().len(),
            26
        );
        assert_eq!(
            window.code_bytes(&bus, &(), 0x2000_001e, 64).unwrap().len(),
            2
        );
        assert_eq!(window.code_bytes(&bus, &(), 0x2000_0020, 64), None);
    }

    /// The executor's optional halfword path must agree with the checked
    /// fetch at each halfword, including an MPU boundary and SRAM's end.
    #[test]
    fn fast_fetch_matches_checked_fetch_at_boundaries() {
        let mut sys = Rp2350System::new();
        sys.bus
            .sram_mut()
            .load(0x2000_001E, &[0x00, 0xF0, 0x00, 0x80]);
        sys.bus.sram_mut().load(0x2008_1FFE, &[0x00, 0xF0]);
        let rom_end = sys.bus.rom().base() + sys.bus.rom().size() as u32;
        let xip_end = sys.bus.xip().base() + sys.bus.xip().size() as u32;
        let cases = [
            (false, 0, true),
            (true, rom_end - 2, true),
            (false, rom_end, false),
            (false, 0x1000_0000, true),
            (true, xip_end - 2, true),
            (false, xip_end, false),
            (false, 0x2000_001E, true),
            (false, 0x2000_0020, true),
            (false, 0x2008_1FFE, true),
            (false, 0x2008_2000, false),
            (false, 0x4000_0000, false),
            (true, 0x2000_001E, true),
            (true, 0x2000_0020, false),
            (true, 0x2008_1FFE, true),
            (true, 0x2008_2000, false),
            (true, 0x4000_0000, false),
        ];
        for (mpu_on, address, fast_expected) in cases {
            let mut mpu = Mpu::new();
            if mpu_on {
                // Region 0 permits the first halfword; region 1 is XN.
                // The 32-bit prefix at +0x1e crosses their 32-byte boundary.
                mpu.write(crate::mpu::reg::MAIR0, 0x44);
                mpu.write(crate::mpu::reg::RNR, 0);
                mpu.write(crate::mpu::reg::RBAR, 0x2000_0002);
                mpu.write(crate::mpu::reg::RLAR, 0x2000_0001);
                mpu.write(crate::mpu::reg::RNR, 1);
                mpu.write(crate::mpu::reg::RBAR, 0x2000_0023);
                mpu.write(crate::mpu::reg::RLAR, 0x2000_0021);
                mpu.write(
                    crate::mpu::reg::CTRL,
                    crate::mpu::ctrl::ENABLE | crate::mpu::ctrl::PRIVDEFENA,
                );
            }
            let mut effects = BusEffects::default();
            let inner = SystemBus {
                bus: &mut sys.bus,
                periph: &mut sys.periph,
                dma: &mut sys.dma,
                monitor: &mut sys.global_monitor,
                tick: sys.current_tick,
                local: CoreBusBinding {
                    arm_privileged: Some(true),
                    nvic: &mut sys.nvic0,
                    scs: &mut sys.scs0,
                    irq_mask: crate::nvic::IrqMask::default(),
                    core_id: 0,
                },
                effects: &mut effects,
            };
            let mut bus = MpuCheckedBus::new(inner, &mut mpu, true, false);
            let fast = bus.fetch16_fast(&(), address);
            let window = bus.fetch_window(&(), address);
            assert_eq!(window.contains(address), fast_expected);
            if window.contains(address) {
                assert_eq!(Some(bus.window_read16(&window, address)), fast);
                if address == 0x2008_1ffe {
                    bus.write16(&(), address, 0x1234).unwrap();
                    assert_eq!(bus.window_read16(&window, address), 0x1234);
                    bus.write16(&(), address, fast.unwrap()).unwrap();
                }
            }
            let checked = bus.fetch16(&(), address);
            assert_eq!(fast.is_some(), fast_expected, "MPU {mpu_on}, {address:#x}");
            if let Some(value) = fast {
                assert_eq!(checked, Ok(value), "MPU {mpu_on}, {address:#x}");
            }
            if (mpu_on && address == 0x2000_0020) || address == 0x4000_0000 {
                assert_eq!(
                    checked,
                    Err(BusError::AccessViolation { address }),
                    "MPU {mpu_on}, {address:#x}"
                );
            }
            if address == 0x2008_2000 {
                assert_eq!(checked, Err(BusError::Unmapped { address }));
            }
        }
    }

    #[test]
    fn fast_fetch_matches_checked_fetch_for_privilege_and_priority() {
        let mut sys = Rp2350System::new();
        sys.bus.sram_mut().load(0x2000_0040, &[0x34, 0x12]);
        sys.bus.sram_mut().load(0x2000_0080, &[0x78, 0x56]);
        // AP=0b10 is privileged-only read-only, with execution permitted.
        // The second address has no matching region.
        for (address, negative_priority, expected) in [
            (0x2000_0040, false, None),
            (0x2000_0040, true, Some(0x1234)),
            (0x2000_0080, false, None),
        ] {
            let mut mpu = Mpu::new();
            mpu.write(crate::mpu::reg::MAIR0, 0x44);
            mpu.write(crate::mpu::reg::RNR, 0);
            mpu.write(crate::mpu::reg::RBAR, 0x2000_0044);
            mpu.write(crate::mpu::reg::RLAR, 0x2000_0041);
            mpu.write(crate::mpu::reg::CTRL, crate::mpu::ctrl::ENABLE);
            let mut effects = BusEffects::default();
            let inner = SystemBus {
                bus: &mut sys.bus,
                periph: &mut sys.periph,
                dma: &mut sys.dma,
                monitor: &mut sys.global_monitor,
                tick: sys.current_tick,
                local: CoreBusBinding {
                    arm_privileged: Some(true),
                    nvic: &mut sys.nvic0,
                    scs: &mut sys.scs0,
                    irq_mask: crate::nvic::IrqMask::default(),
                    core_id: 0,
                },
                effects: &mut effects,
            };
            let mut bus = MpuCheckedBus::new(inner, &mut mpu, false, negative_priority);
            let window = bus.fetch_window(&(), address);
            assert_eq!(window.contains(address), expected.is_some());
            if let Some(value) = expected {
                assert_eq!(bus.window_read16(&window, address), value);
            }
            assert_eq!(bus.fetch16_fast(&(), address), expected);
            assert_eq!(
                bus.fetch16(&(), address),
                expected.ok_or(BusError::AccessViolation { address })
            );
        }
    }
}

#[cfg(test)]
#[path = "system/xip_slow_tests.rs"]
mod xip_slow_tests;

#[cfg(test)]
#[path = "system/rom_mmio_tests.rs"]
mod rom_mmio_tests;

#[cfg(test)]
mod host_input_contract_tests {
    use super::*;
    pub(super) fn test_bus<'a>(
        sys: &'a mut Rp2350System,
        effects: &'a mut BusEffects,
    ) -> SystemBus<'a> {
        test_bus_with::<true>(sys, effects)
    }
    pub(super) fn test_bus_with<'a, const WATCH: bool>(
        sys: &'a mut Rp2350System,
        effects: &'a mut BusEffects,
    ) -> CpuBus<'a, CoreBusBinding<'a>, WATCH> {
        CpuBus {
            bus: &mut sys.bus,
            periph: &mut sys.periph,
            dma: &mut sys.dma,
            monitor: &mut sys.global_monitor,
            tick: sys.current_tick,
            local: CoreBusBinding {
                arm_privileged: Some(true),
                nvic: &mut sys.nvic0,
                scs: &mut sys.scs0,
                irq_mask: crate::nvic::IrqMask::default(),
                core_id: 0,
            },
            effects,
        }
    }
    fn bus_read(sys: &mut Rp2350System, offset: u32) -> u32 {
        let mut effects = BusEffects::default();
        let mut bus = SystemBus {
            bus: &mut sys.bus,
            periph: &mut sys.periph,
            dma: &mut sys.dma,
            monitor: &mut sys.global_monitor,
            tick: sys.current_tick,
            local: CoreBusBinding {
                arm_privileged: Some(true),
                nvic: &mut sys.nvic0,
                scs: &mut sys.scs0,
                irq_mask: crate::nvic::IrqMask::default(),
                core_id: 0,
            },
            effects: &mut effects,
        };
        bus.read32(&(), SIO_BASE + offset).unwrap()
    }

    #[test]
    fn high_bank_overrides_after_null_function() {
        let mut sys = Rp2350System::new();
        enable_pads(&mut sys, &[40]);
        let addr = IO_BANK0_BASE + 8 * 40;
        sys.periph
            .io_bank0
            .write(addr + 4, 31 | 3 << 12 | 3 << 14 | 1 << 16);
        assert_eq!(bus_read(&mut sys, 8) & 256, 0);
        assert_eq!(
            sys.periph.read_io(addr),
            1 << 9 | 1 << 13 | 1 << 17 | 1 << 26
        );
    }
    #[test]
    fn sio_bus_reads_input_and_output_pad_levels() {
        let mut sys = Rp2350System::new();
        enable_pads(&mut sys, &[3, 35]);
        sys.set_external_gpio_input((1 << 3) | (1 << 35));
        assert_eq!(bus_read(&mut sys, 4) & 8, 0);
        sys.current_tick = Tick(2);
        assert_eq!(bus_read(&mut sys, 4) & 8, 8);
        assert_eq!(sys.periph.sio_debug_read(0, 4) & 8, 8);
        assert_eq!(bus_read(&mut sys, 8) & 8, 8);
        sys.periph
            .io_bank0
            .write(IO_BANK0_BASE + 4 + 3 * 8, u32::from(FUNCSEL_SIO));
        sys.periph.sio.gpio.set_oe(1 << 3);
        sys.periph.sio.gpio.set_out(0);
        resolve_gpio_with(
            &sys.periph,
            &mut sys.resolved_gpio,
            &mut sys.resolved_gpio_hi,
            &mut sys.profile,
        );
        assert_eq!(bus_read(&mut sys, 4) & 8, 0);
        sys.periph.sio.gpio.set_out(1 << 3);
        // Readback follows the new output before the next settle tick.
        assert_eq!(bus_read(&mut sys, 4) & 8, 8);
        assert_eq!(sys.periph.sio_debug_read(0, 4) & 8, 8);
        resolve_gpio_with(
            &sys.periph,
            &mut sys.resolved_gpio,
            &mut sys.resolved_gpio_hi,
            &mut sys.profile,
        );
        assert_eq!(bus_read(&mut sys, 4) & 8, 8);
    }

    #[test]
    fn pio_wait_and_in_sample_host_change() {
        let mut sys = Rp2350System::new();
        enable_pads(&mut sys, &[3]);
        sys.bus
            .sram_mut()
            .load(0x2000_0000, &0xe7feu16.to_le_bytes());
        let CpuCore::Arm(core) = &mut sys.core0 else {
            unreachable!()
        };
        core.reg.set_pc(0x2000_0000);
        core.reg.set_sp_main(0x2008_0000);
        sys.periph.pio0.instr_mem[0] = 0x20a0;
        sys.periph.pio0.instr_mem[1] = 0x4001;
        sys.periph.pio0.sm_config[0].in_base = 3;
        sys.periph.pio0.set_ctrl(1, Tick::ZERO);
        sys.periph.start_pio_inputs(0);
        sys.step_one();
        assert_eq!(sys.periph.pio0.sm[0].pc, 0);
        sys.set_external_gpio_input(1 << 3);
        // §11.5.6.3. WAIT observes the synchronised input two clocks later.
        for _ in 0..2 {
            assert!(sys.step_one());
            assert_eq!(sys.periph.pio0.sm[0].pc, 0);
        }
        sys.step_one();
        assert_eq!(sys.periph.pio0.sm[0].pc, 1);
        sys.step_one();
        assert_ne!(sys.periph.pio0.sm[0].isr, 0);
    }

    #[test]
    fn sio_input_reflects_pio_driven_pad() {
        let mut sys = Rp2350System::new();
        enable_pads(&mut sys, &[0]);
        sys.bus
            .sram_mut()
            .load(0x2000_0000, &0xe7feu16.to_le_bytes());
        let CpuCore::Arm(core) = &mut sys.core0 else {
            unreachable!()
        };
        core.reg.set_pc(0x2000_0000);
        core.reg.set_sp_main(0x2008_0000);
        sys.set_external_gpio_input(0);
        sys.periph
            .io_bank0
            .write(IO_BANK0_BASE + 4, u32::from(FUNCSEL_PIO0));
        sys.periph.pio0.instr_mem[0] = 0xe081;
        sys.periph.pio0.instr_mem[1] = 0xe001;
        sys.periph.pio0.instr_mem[2] = 0x0002;
        sys.periph.pio0.sm_config[0].set_base = 0;
        sys.periph.pio0.sm_config[0].set_count = 1;
        sys.periph.pio0.set_ctrl(1, Tick::ZERO);
        sys.step_one();
        sys.step_one();
        assert_eq!(bus_read(&mut sys, 4) & 1, 1);
    }

    #[test]
    fn usb_denied_dma_raises_channel_error_without_writing() {
        for (read, write, bit) in [
            (sysctrl::USB_DPRAM, 0x2000_0000, 30),
            (0x2000_0000, sysctrl::USB_REGS + 0x2094, 29),
        ] {
            let mut sys = Rp2350System::new();
            sys.bus.sram_mut().write32(0x2000_0000, 32);
            sys.periph
                .sysctrl
                .rom
                .accessctrl
                .write(0x48, 0xacce_0040, WriteKind::Clr);
            sys.dma.write_reg(0, read, WriteKind::Normal);
            sys.dma.write_reg(4, write, WriteKind::Normal);
            sys.dma.write_reg(8, 1, WriteKind::Normal);
            sys.dma
                .write_reg(12, 1 | (2 << 2) | (63 << 17), WriteKind::Normal);
            sys.step_dma();
            assert_ne!(sys.dma.read_reg(12) & (1 << bit), 0);
            assert_eq!(sys.bus.sram().read32(0x2000_0000), Some(32));
            assert!(!sys.periph.sysctrl.usb.irq);
        }
    }

    #[test]
    fn usb_dma_obeys_reset_without_losing_dpram() {
        let mut sys = Rp2350System::new();
        let mut dma = sys.make_dma_bus();
        let force = sysctrl::USB_REGS + 0x94;
        assert!(dma.write32(sysctrl::USB_DPRAM, 123));
        assert!(dma.write32(0x4002_2000, sysctrl::RESET_USBCTRL));
        assert!(dma.write32(force, 32));
        assert_eq!(dma.read32(force), Some(0));
        assert!(dma.write32(0x4002_3000, sysctrl::RESET_USBCTRL));
        assert!(dma.write32(force, 32));
        assert_eq!(dma.read32(force), Some(32));
        assert_eq!(dma.read32(sysctrl::USB_DPRAM), Some(123));
    }

    #[test]
    fn usb_dma_lanes_permissions_and_level_irq() {
        let mut sys = Rp2350System::new();
        sys.core1_running = true;
        let ram = sysctrl::USB_DPRAM;
        let regs = sysctrl::USB_REGS;
        let mut dma = sys.make_dma_bus();
        assert!(dma.write32(ram, 0x1234_5678));
        assert!(dma.write16(ram + 2, 0xabcd));
        assert!(dma.write8(ram + 1, 0xef));
        assert_eq!(dma.read32(ram), Some(0xabcd_ef78));
        assert_eq!(dma.read16(ram + 2), Some(0xabcd));
        assert_eq!(dma.read8(ram + 1), Some(0xef));
        assert!(dma.write32(regs + 0x2094, 32));
        dma.0
            .periph
            .sysctrl
            .rom
            .accessctrl
            .write(0x48, 0xacce_0028, WriteKind::Normal);
        assert!(!dma.write32(regs + 0x3094, 32));
        assert_eq!(dma.read32(ram), None);
        let mut effects = BusEffects::default();
        let mut bus = test_bus(&mut sys, &mut effects);
        assert!(bus.read32(&(), regs + 0x98).is_err());
        assert!(bus.write32(&(), ram, 0).is_err());
        for _ in 0..2 {
            sys.current_tick.0 += 1;
            sys.settle_tick();
            assert!(sys.nvic0.is_pending(14) && sys.nvic1.is_pending(14));
            sys.nvic0.clear_pending(14);
            sys.nvic1.clear_pending(14);
        }
        sysctrl::write(&mut sys.periph, regs + 0x94, 32, WriteKind::Clr, 2);
        sys.current_tick.0 += 1;
        sys.settle_tick();
        assert!(!sys.nvic0.is_pending(14) && !sys.nvic1.is_pending(14));
    }
    #[test]
    fn bringup_mmio_aliases_and_subwords_reach_cpu_bus() {
        let mut sys = Rp2350System::new();
        let mut effects = BusEffects::default();
        let mut bus = test_bus(&mut sys, &mut effects);
        for (base, offset, reset, mask) in [
            (0x4003_8000, 4, 0x116, 0x1ff),
            (0x4004_0000, 4, 0x56, 0x1ff),
            (0x4003_0000, 0x14, 0, 0x3003_f01f),
            (0x4000_8000, 0xc, 6, 0xe),
            (0x4001_8000, 8, 0, 0x01ff_ffff),
            (0x5011_0000, 0x4c, 0x8000, 0xff0f_8f4e),
        ] {
            assert_eq!(bus.read32(&(), base + offset).unwrap(), reset);
            bus.write32(&(), base + 0x2000 + offset, mask).unwrap();
            assert_eq!(bus.read32(&(), base + offset).unwrap(), reset | mask);
            bus.write32(&(), base + 0x1000 + offset, mask).unwrap();
            assert_eq!(bus.read32(&(), base + offset).unwrap(), reset & !mask);
            bus.write32(&(), base + 0x2000 + offset, mask).unwrap();
            bus.write32(&(), base + 0x3000 + offset, mask).unwrap();
            assert_eq!(bus.read32(&(), base + offset).unwrap(), reset & !mask);
        }
        let ram = sysctrl::BOOTRAM + 0x20;
        bus.write32(&(), ram, 0x1234_5678).unwrap();
        bus.write8(&(), ram + 1, 0xab).unwrap();
        bus.write16(&(), ram + 2, 0xcdef).unwrap();
        assert_eq!(bus.read32(&(), ram).unwrap(), 0xcdef_ab78);
        let dpram = sysctrl::USB_DPRAM + 0x100;
        bus.write32(&(), dpram, 0x1122_3344).unwrap();
        bus.write8(&(), dpram + 3, 0x99).unwrap();
        assert_eq!(bus.read32(&(), dpram).unwrap(), 0x9922_3344);
    }

    #[test]
    fn rom_psm_proc1_force_off_holds_and_restarts_core1() {
        let Some(path) = mimop_testkit::bootrom::supplied_rp2350_rom() else {
            return;
        };
        let rom = bootrom::BootRom::new(std::fs::read(path).unwrap()).unwrap();
        let reset_pc = rom.reset_pc();
        let reset_sp = rom.initial_sp_word() & !3;
        let stepping = match rom.version() {
            2 => "A2",
            3 => "A3",
            4 => "A4",
            _ => panic!("unsupported ROM version"),
        };
        let variant = crate::errata::REGISTRY.variant(stepping, "QFN60").unwrap();
        let mut sys = Rp2350System::with_errata(crate::errata::ErrataConfig::new(variant)).unwrap();
        sys.set_boot_mode(bootrom::BootMode::RomFlash(rom)).unwrap();
        assert!(sys.core1_is_running());
        let watchdog_deadline = sys.periph.sysctrl.watchdog.watchdog_deadline();
        {
            let mut effects = BusEffects::default();
            let mut bus = test_bus(&mut sys, &mut effects);
            let vector = bus.read32(&(), 0).unwrap();
            bus.write32(&(), 0, !vector).unwrap();
            assert_eq!(bus.read32(&(), 0).unwrap(), vector);
            bus.write32(&(), 0x4001_a004, 1 << 24).unwrap();
            assert_eq!(bus.read32(&(), 0x4001_8004).unwrap(), 1 << 24);
        }
        assert_eq!(
            sys.periph.sysctrl.watchdog.watchdog_deadline(),
            watchdog_deadline
        );
        let hold_effect = sys.periph.sysctrl.rom.take_pending_action();
        sys.handle_rom_mmio_effect(0, hold_effect);
        assert!(!sys.core1_is_running());
        if let CpuCore::Arm(state) = &mut sys.core1 {
            state.reg.set_pc(0x2000_0100);
        }
        {
            let mut effects = BusEffects::default();
            test_bus(&mut sys, &mut effects)
                .write32(&(), 0x4001_b004, 1 << 24)
                .unwrap();
        }
        let release_effect = sys.periph.sysctrl.rom.take_pending_action();
        sys.handle_rom_mmio_effect(0, release_effect);
        assert!(sys.core1_is_running());
        let CpuCore::Arm(state) = &sys.core1 else {
            unreachable!()
        };
        assert_eq!(state.reg.pc(), reset_pc);
        assert_eq!(state.reg.sp_main(), reset_sp);
    }

    #[test]
    fn rom_flash_load_elf_clears_lenient_registers() {
        let Some(fw) = mimop_testkit::firmware::build_pico_sdk_rp2350(env!("CARGO_MANIFEST_DIR"))
        else {
            return;
        };
        let mut bytes = bootrom::ROM_IMAGE.to_vec();
        bytes[..4].copy_from_slice(&0x2008_2000u32.to_le_bytes());
        bytes[4..8].copy_from_slice(&0x601u32.to_le_bytes());
        bytes[0x600..0x602].copy_from_slice(&0xe7feu16.to_le_bytes());
        let mut sys = Rp2350System::new();
        sys.set_boot_mode(bootrom::BootMode::RomFlash(
            bootrom::BootRom::new(bytes).unwrap(),
        ))
        .unwrap();
        sys.set_mmio_policy(MmioPolicy::Lenient);
        let store = sys.lenient_mmio.as_mut().unwrap();
        store.write(
            0x400f_0000,
            0x1234_5678,
            u32::MAX,
            mimop::lenient_mmio::MmioWriteKind::Normal,
        );
        assert_eq!(store.read(0x400f_0000), 0x1234_5678);
        sys.load_elf(&fw.hello_serial).unwrap();
        assert_eq!(sys.lenient_mmio.as_ref().unwrap().read(0x400f_0000), 0);
    }

    #[test]
    fn rom_psm_proc1_write_releases_core1_during_run_until() {
        let Some(path) = mimop_testkit::bootrom::supplied_rp2350_rom() else {
            return;
        };
        let rom = bootrom::BootRom::new(std::fs::read(path).unwrap()).unwrap();
        let reset_pc = rom.reset_pc();
        let stepping = match rom.version() {
            2 => "A2",
            3 => "A3",
            4 => "A4",
            _ => panic!("unsupported ROM version"),
        };
        let variant = crate::errata::REGISTRY.variant(stepping, "QFN60").unwrap();
        let mut sys = Rp2350System::with_errata(crate::errata::ErrataConfig::new(variant)).unwrap();
        sys.set_boot_mode(bootrom::BootMode::RomFlash(rom)).unwrap();
        const CODE: u32 = 0x2000_0000;
        sys.bus.sram_mut().load(CODE, &[0x08, 0x60, 0xfe, 0xe7]);
        sys.bus.sram_mut().load(CODE + 0x100, &[0xfe, 0xe7]);
        let CpuCore::Arm(core0) = &mut sys.core0 else {
            unreachable!()
        };
        core0.reg.set_pc(CODE);
        core0.reg.r[0] = 1 << 24;
        core0.reg.r[1] = 0x4001_a004;
        let CpuCore::Arm(core1) = &mut sys.core1 else {
            unreachable!()
        };
        core1.reg.set_pc(CODE + 0x100);
        sys.run_until(Tick(2));
        assert!(sys.batched_ticks > 0);
        assert!(!sys.core1_is_running());
        let CpuCore::Arm(core0) = &mut sys.core0 else {
            unreachable!()
        };
        core0.reg.r[1] = 0x4001_b004;
        core0.reg.set_pc(CODE);
        let batched_before_release = sys.batched_ticks;
        sys.run_until(Tick(10));
        assert!(sys.batched_ticks > batched_before_release);
        assert!(sys.core1_is_running());
        let CpuCore::Arm(core1) = &sys.core1 else {
            unreachable!()
        };
        assert_ne!(core1.reg.pc(), CODE + 0x100);
        assert!(core1.reg.pc() >= reset_pc);
    }

    #[test]
    fn rom_mmio_actions_match_batch_at_writing_tick() {
        use mimop::state::SaveState;
        let mut bytes = vec![0; bootrom::ROM_SIZE];
        bytes[..4].copy_from_slice(&0x2008_2000u32.to_le_bytes());
        bytes[4..8].copy_from_slice(&0x101u32.to_le_bytes());
        bytes[0x10..0x14].copy_from_slice(b"Mu\x02\x04");
        bytes[0x100..0x102].copy_from_slice(&[0xfe, 0xe7]);
        let rom = bootrom::BootRom::new(bytes).unwrap();
        let mut stepped = Rp2350System::new();
        stepped
            .set_boot_mode(bootrom::BootMode::RomFlash(rom))
            .unwrap();
        const CODE: u32 = 0x2000_0000;
        stepped.bus.sram_mut().load(CODE, &[0x08, 0x60, 0xfe, 0xe7]);
        let CpuCore::Arm(core0) = &mut stepped.core0 else {
            unreachable!()
        };
        core0.reg.set_pc(CODE);
        core0.reg.r[0] = 1 << 24;
        core0.reg.r[1] = 0x4001_a004;
        let mut batched = stepped.fork().unwrap();
        assert!(stepped.step_one());
        batched.run_until(Tick(1));
        assert_eq!(stepped.current_tick, Tick(1));
        assert!(!stepped.core1_is_running());
        assert_eq!(stepped.save_state().unwrap(), batched.save_state().unwrap());

        for sys in [&mut stepped, &mut batched] {
            let CpuCore::Arm(core0) = &mut sys.core0 else {
                unreachable!()
            };
            core0.reg.set_pc(CODE);
            core0.reg.r[1] = 0x4001_b004;
        }
        assert!(stepped.step_one());
        batched.run_until(Tick(2));
        assert_eq!(stepped.current_tick, Tick(2));
        assert!(stepped.core1_is_running());
        assert_eq!(stepped.save_state().unwrap(), batched.save_state().unwrap());

        for sys in [&mut stepped, &mut batched] {
            let CpuCore::Arm(core0) = &mut sys.core0 else {
                unreachable!()
            };
            core0.reg.set_pc(CODE);
            core0.reg.r[0] = 0x05fa_0004;
            core0.reg.r[1] = 0xe000_ed0c;
        }
        assert!(stepped.step_one());
        batched.run_until(Tick(3));
        assert_eq!(stepped.current_tick, Tick(3));
        let CpuCore::Arm(core0) = &stepped.core0 else {
            unreachable!()
        };
        assert_eq!(core0.reg.pc(), 0x100);
        assert_eq!(stepped.save_state().unwrap(), batched.save_state().unwrap());
    }

    #[test]
    fn rom_sysresetreq_after_cpu_only_batch_matches_step_one() {
        use mimop::state::SaveState;

        let mut bytes = vec![0; bootrom::ROM_SIZE];
        bytes[..4].copy_from_slice(&0x2008_2000u32.to_le_bytes());
        bytes[4..8].copy_from_slice(&0x101u32.to_le_bytes());
        bytes[0x10..0x14].copy_from_slice(b"Mu\x02\x04");
        bytes[0x100..0x102].copy_from_slice(&[0xfe, 0xe7]);
        let mut stepped = Rp2350System::new();
        stepped
            .set_boot_mode(bootrom::BootMode::RomFlash(
                bootrom::BootRom::new(bytes).unwrap(),
            ))
            .unwrap();
        const CODE: u32 = 0x2000_0000;
        stepped
            .bus
            .sram_mut()
            .load(CODE, &[0x00, 0xbf, 0x00, 0xbf, 0x08, 0x60, 0xfe, 0xe7]);
        let CpuCore::Arm(core0) = &mut stepped.core0 else {
            unreachable!()
        };
        core0.reg.set_pc(CODE);
        core0.reg.r[0] = 0x05fa_0004;
        core0.reg.r[1] = 0xe000_ed0c;
        let mut batched = stepped.fork().unwrap();
        for _ in 0..3 {
            assert!(stepped.step_one());
        }
        batched.run_until(Tick(3));
        assert!(batched.batched_ticks > 0);
        assert_eq!(stepped.current_tick, Tick(3));
        let CpuCore::Arm(core0) = &stepped.core0 else {
            unreachable!()
        };
        assert_eq!(core0.reg.pc(), 0x100);
        assert_eq!(stepped.save_state().unwrap(), batched.save_state().unwrap());
    }

    #[test]
    fn rom_xip_uncached_translated_alias_reads_plain_and_slow() {
        let mut sys = Rp2350System::new();
        sys.periph.qmi = Some(crate::qmi::Qmi::with_flash(sys.flash_chip()));
        sys.bus
            .xip_mut()
            .load(0x1000_0010, &[0x12, 0x34, 0x56, 0x78]);
        sys.bus
            .xip_mut()
            .load(0x1000_1010, &[0x12, 0x34, 0x56, 0x78]);
        for slow in [false, true] {
            if slow {
                let (periph, bus) = (&mut sys.periph, &mut sys.bus);
                periph.qmi.as_mut().unwrap().write_mapped(
                    bus,
                    0x34,
                    0x0400_0001,
                    mimop::components::spi_nor::LineLevels(
                        [mimop::components::spi_nor::LineLevel::Floating; 4],
                    ),
                );
            }
            let mut effects = BusEffects::default();
            let mut bus = test_bus(&mut sys, &mut effects);
            assert_eq!(bus.read32(&(), 0x1400_0010).unwrap(), 0x7856_3412);
            assert_eq!(bus.read16(&(), 0x1400_0012).unwrap(), 0x7856);
            assert_eq!(bus.read32(&(), 0x1000_0010).unwrap(), 0x7856_3412);
            assert_eq!(bus.read32(&(), 0x1c00_0010).unwrap(), 0x7856_3412);
            for m1 in [0x1100_0010, 0x1500_0010, 0x1d00_0010] {
                assert_eq!(bus.read32(&(), m1).unwrap(), u32::MAX);
            }
            bus.write32(&(), 0x1800_0010, 0x1234_5678).unwrap();
        }
        let mut direct = Rp2350System::new();
        let mut effects = BusEffects::default();
        assert!(
            test_bus(&mut direct, &mut effects)
                .write32(&(), 0x1800_0010, 0x1234_5678)
                .is_ok()
        );
    }

    #[test]
    fn bootlock_claims_only_on_cpu_read_and_rom_global_reset_releases() {
        let mut sys = Rp2350System::new();
        let lock = sysctrl::BOOTRAM + 0x80c;
        {
            let mut effects = BusEffects::default();
            let mut bus = test_bus(&mut sys, &mut effects);
            assert_eq!(bus.read32(&(), lock).unwrap(), 1);
            assert_eq!(bus.read32(&(), lock).unwrap(), 0);
            assert_eq!(bus.read32(&(), lock + 4).unwrap(), 2);
            assert_eq!(bus.read32(&(), lock - 4).unwrap(), 0xfc);
            bus.write8(&(), lock + 1, 0).unwrap();
            assert_eq!(bus.read32(&(), lock - 4).unwrap(), 0xfd);
        }
        assert_eq!(
            sys.read_memory_u64(lock as u64, mimop::assert_dsl::MemWidth::U32),
            Some(0)
        );
        assert_eq!(sys.periph.sysctrl.bootram.read((lock - 4) & 0xfff), 0xfd);
        let CpuCore::Arm(core) = &mut sys.core0 else {
            unreachable!()
        };
        core.reg.set_pc(crate::bootrom::STATE_RESET_ADDR & !1);
        core.reg.r[0] = 4;
        core.reg.set_lr(0x2000_0001);
        core.reg.set_sp_main(0x2008_0000);
        sys.bus
            .sram_mut()
            .load(0x2000_0000, &0xe7feu16.to_le_bytes());
        for _ in 0..15 {
            assert!(sys.step_one(), "{:?}", sys.halt_reason());
        }
        assert_eq!(sys.periph.sysctrl.bootram.read((lock - 4) & 0xfff), 0xff);
    }

    fn read_timer(system: &mut Rp2350System) {
        let mut effects = BusEffects::default();
        let mut bus = SystemBus {
            bus: &mut system.bus,
            periph: &mut system.periph,
            dma: &mut system.dma,
            monitor: &mut system.global_monitor,
            tick: Tick(0),
            local: CoreBusBinding {
                arm_privileged: Some(true),
                nvic: &mut system.nvic0,
                scs: &mut system.scs0,
                irq_mask: crate::nvic::IrqMask::default(),
                core_id: 0,
            },
            effects: &mut effects,
        };
        bus.read32(&(), TIMER0_BASE + 0x0c).unwrap();
    }

    #[test]
    fn timer_reads_record_tick_leniency_only_when_generator_stopped() {
        let mut sys = Rp2350System::new();
        assert!(!sys.leniencies().contains(&Leniency::TimerWithoutTick));
        read_timer(&mut sys);
        assert!(sys.leniencies().contains(&Leniency::TimerWithoutTick));
        let mut running = Rp2350System::new();
        sysctrl::write(&mut running.periph, 0x4010_8018, 1, WriteKind::Set, 0);
        read_timer(&mut running);
        assert!(!running.leniencies().contains(&Leniency::TimerWithoutTick));
    }

    #[test]
    fn watchdog_deadline_resets_at_expiry() {
        for batched in [false, true] {
            let mut sys = Rp2350System::new();
            sys.bus
                .sram_mut()
                .load(0x2000_0000, &0xe7feu16.to_le_bytes());
            sys.bus
                .sram_mut()
                .load(0x2000_0100, &0xe7feu16.to_le_bytes());
            let CpuCore::Arm(core) = &mut sys.core0 else {
                unreachable!()
            };
            core.reg.set_pc(0x2000_0000);
            core.reg.set_sp_main(0x2008_0000);
            sysctrl::write(&mut sys.periph, 0x400d_8004, 10, WriteKind::Normal, 0);
            sysctrl::write(&mut sys.periph, 0x4010_8034, 11, WriteKind::Normal, 0);
            sysctrl::write(&mut sys.periph, 0x4010_8030, 1, WriteKind::Set, 0);
            sysctrl::write(&mut sys.periph, 0x400d_8000, 1 << 30, WriteKind::Set, 0);
            sys.periph.sysctrl.psm.write(8, 1 << 23, WriteKind::Normal);
            sys.boot_target = Some(image_def::BootTarget {
                pc: 0x2000_0100,
                sp: 0x2008_1000,
                vtor: 0,
                msplim: None,
                arch: Arch::Arm,
            });
            if batched {
                sys.run_until(Tick(1500));
            } else {
                while sys.current_tick < Tick(1500) {
                    sys.step_one();
                }
            }
            assert!(!sys.is_halted());
            assert_eq!(sys.periph.sysctrl.watchdog.read(8, 1500), 0);
            let CpuCore::Arm(core) = &sys.core0 else {
                unreachable!()
            };
            assert_eq!(
                (core.reg.pc(), core.reg.sp_main()),
                (0x2000_0000, 0x2008_0000)
            );
            if batched {
                sys.run_until(Tick(1501));
            } else {
                sys.step_one();
            }
            assert!(!sys.is_halted());
            assert_eq!(sys.current_tick, Tick(1501));
            assert_eq!(sys.periph.sysctrl.watchdog.read(8, 1501), 1);
            let CpuCore::Arm(core) = &sys.core0 else {
                unreachable!()
            };
            assert_eq!(
                (core.reg.pc(), core.reg.sp_main()),
                (0x2000_0100, 0x2008_1000)
            );
        }
    }

    #[test]
    fn watchdog_trigger_resets_at_end_of_writing_tick() {
        let mut sys = Rp2350System::new();
        sysctrl::write(&mut sys.periph, 0x400d_8000, 1 << 31, WriteKind::Set, 0);
        assert!(sys.step_one());
        assert_eq!(sys.current_tick, Tick(1));
        assert_eq!(sys.periph.sysctrl.watchdog.read(8, 1), 2);
    }

    #[test]
    fn pad_isolation_and_ie_gate_sio() {
        let mut sys = Rp2350System::new();
        sys.periph
            .io_bank0
            .write(IO_BANK0_BASE + 4, FUNCSEL_SIO as u32);
        sys.periph.sio.gpio.set_oe(1);
        sys.periph.sio.gpio.set_out(1);
        for (cfg, oe, input) in [(0x156, 0, 0), (0x16, 1, 0), (0x56, 1, 1), (0xd6, 0, 0)] {
            sysctrl::write(&mut sys.periph, 0x4003_8004, cfg, WriteKind::Normal, 0);
            sys.resolve_gpio();
            assert_eq!(sys.resolved_gpio.oe(), oe);
            assert_eq!(bus_read(&mut sys, 4), input);
        }
    }
    fn variant_read32(sys: &mut Rp2350System, addr: u32) -> u32 {
        let mut effects = BusEffects::default();
        test_bus(sys, &mut effects).read32(&(), addr).unwrap()
    }
    fn variant_write32(sys: &mut Rp2350System, addr: u32, value: u32) {
        let mut effects = BusEffects::default();
        test_bus(sys, &mut effects)
            .write32(&(), addr, value)
            .unwrap();
    }
    #[test]
    fn variant_registers_rom_and_e2_alias() {
        use crate::errata::{ErrataConfig, Override};

        for (step, revision, rom_byte) in [("A2", 2, 2), ("A3", 3, 3), ("A4", 3, 4)] {
            for (package, sel) in [("QFN60", 1), ("QFN80", 0)] {
                let variant = crate::errata::REGISTRY.variant(step, package).unwrap();
                let mut sys = Rp2350System::with_errata(ErrataConfig::new(variant)).unwrap();
                assert_eq!(variant_read32(&mut sys, 0x4000_0000) >> 28, revision);
                assert_eq!(variant_read32(&mut sys, 0x4000_0004), sel);
                assert_eq!(sys.bus.rom().read8(0x13), Some(rom_byte));
                assert_eq!(variant_read32(&mut sys, 0xd000_0100), 1);
                variant_write32(&mut sys, 0xd000_0180, 0);
                assert_eq!(variant_read32(&mut sys, 0xd000_005c) & 1, 0);
                let mut off = Rp2350System::with_errata(
                    ErrataConfig::new(variant).with_override("RP2350-E2", Override::ForceOff),
                )
                .unwrap();
                assert_eq!(variant_read32(&mut off, 0xd000_0100), 1);
                variant_write32(&mut off, 0xd000_0180, 0);
                assert_eq!(variant_read32(&mut off, 0xd000_005c) & 1, 1);
            }
        }
    }
}

impl mimop::state::SaveState for Rp2350System {
    fn save_state_with(
        &self,
        codec: mimop::state::StateCodec,
    ) -> Result<Vec<u8>, mimop::state::StateError> {
        mimop::state::encode_state_with(
            mimop::state::StateMeta {
                id: "mimop-rp2350",
                variant: &postcard::to_allocvec(&(self.variant, self.errata))
                    .map_err(|e| mimop::state::StateError::Codec(e.to_string()))?,
                schema_version: crate::state::RP2350_STATE_SCHEMA_VERSION,
                firmware_fingerprint: None,
            },
            &self.to_state()?,
            codec,
        )
    }

    fn restore_state(&mut self, bytes: &[u8]) -> Result<(), mimop::state::StateError> {
        let (header, state) = mimop::state::decode_state::<crate::state::Rp2350State>(
            bytes,
            "mimop-rp2350",
            crate::state::RP2350_STATE_SCHEMA_VERSION,
        )?;
        let boot_rom = match &self.boot_mode {
            bootrom::BootMode::RomFlash(rom) => Some(rom),
            bootrom::BootMode::DirectElf => None,
        };
        let new = Self::from_state_with_rom(state, boot_rom)?;
        let variant = postcard::to_allocvec(&(new.variant, new.errata))
            .map_err(|e| mimop::state::StateError::Codec(e.to_string()))?;
        if variant != header.variant {
            return Err(mimop::state::StateError::InvalidState(
                "variant header mismatch".into(),
            ));
        }
        *self = new;
        Ok(())
    }
}

impl Rp2350System {
    pub fn to_state(&self) -> Result<crate::state::Rp2350State, mimop::state::StateError> {
        let Self {
            variant,
            errata,
            e19_watchdog_hang,
            core0,
            core1,
            bus,
            periph,
            lenient_mmio,
            dma,
            nvic0,
            nvic1,
            scs0,
            scs1,
            mpu0,
            mpu1,
            fault_policy,
            lockup,
            core1_running,
            wfe_sleeping,
            wfi_sleeping,
            irq_lines,
            boot_protocol,
            boot_mode,
            image_loaded,
            boot_target,
            rcp,
            global_monitor,
            dma_blocked_write: _,
            quantum: _,      // transient scheduling hints, scratch and diagnostics
            chain_probes: _, // scheduling hint only, every block is validated against live bytes
            block_cache: _,  // cache: blocks are validated against live bytes
            decode_cache: _, // cache: decode memo is keyed by raw encoding
            resolved_gpio,
            resolved_gpio_hi,
            gpio_dirty,
            batch_break: _,
            batched_ticks: _,        // diagnostic counter
            batch_windows: _,        // diagnostic counter
            block_ticks: _,          // diagnostic counter
            fused_ticks: _,          // diagnostic counter
            asleep_skipped_ticks: _, // diagnostic counter
            quiet_loop_entries: _,   // diagnostic counter
            poll_ff_ticks: _,        // diagnostic counter
            poll_ff_armed: _,        // performance-only poll hint
            poll_ff_backoff: _,      // performance-only poll hint
            poll_lap_cache: _,       // cache: poll proof can be rebuilt
            fused_dual_ticks: _,     // diagnostic counter
            batch_exits: _,          // diagnostic counter
            current_tick,
            halted,
            halt_reason,
            profile: _, // diagnostic counter
        } = self;
        let Peripherals {
            irq_poll: _,
            window_due: _,
            pio_config: _,
            pio_inputs: _,
            e3: _,
            e17: _,
            e28: _,
            apb_active,
            apb_pads_dirty,
            quiet_pwm,
            sysctrl,
            qmi,
            sio,
            io_bank0,
            uart0,
            uart1,
            spi_bus,
            spi0,
            spi1,
            i2c0,
            i2c1,
            i2c_bus,
            strips,
            adc,
            pwm,
            timer0,
            timer1,
            pio0,
            pio1,
            pio2,
            hstx,
        } = periph;
        let _ = (
            apb_active,
            apb_pads_dirty,
            quiet_pwm,
            sysctrl,
            qmi,
            sio,
            io_bank0,
            uart0,
            uart1,
            spi_bus,
            spi0,
            spi1,
            i2c0,
            i2c1,
            i2c_bus,
            strips,
            adc,
            pwm,
            timer0,
            timer1,
            pio0,
            pio1,
            pio2,
            hstx,
        ); // every peripheral is retained in the typed aggregate
        let mut bus = bus.clone();
        let boot_rom_sha256 = match boot_mode {
            bootrom::BootMode::RomFlash(rom) => {
                *bus.rom_mut() =
                    mimop_rp_common::memory::FlatMemory::new(RP2350_MEMORY_MAP.rom_base, 0, true);
                Some(rom.sha256())
            }
            bootrom::BootMode::DirectElf => None,
        };
        Ok(crate::state::Rp2350State {
            boot_rom_sha256,
            image_loaded: *image_loaded,
            variant: *variant,
            errata: *errata,
            e19_watchdog_hang: *e19_watchdog_hang,
            core0: core0.clone(),
            core1: core1.clone(),
            bus,
            lenient_mmio: lenient_mmio.as_deref().map(LenientMmio::to_state),
            periph: periph.clone(),
            dma: dma.clone(),
            nvic0: nvic0.clone(),
            nvic1: nvic1.clone(),
            scs0: scs0.clone(),
            scs1: scs1.clone(),
            mpu0: mpu0.clone(),
            mpu1: mpu1.clone(),
            fault_policy: *fault_policy,
            lockup: lockup.clone(),
            core1_running: *core1_running,
            wfe_sleeping: *wfe_sleeping,
            wfi_sleeping: *wfi_sleeping,
            irq_lines: *irq_lines,
            boot_protocol: boot_protocol.clone(),
            boot_target: *boot_target,
            rcp: *rcp,
            global_monitor: global_monitor.clone(),
            resolved_gpio: resolved_gpio.clone(),
            resolved_gpio_hi: resolved_gpio_hi.clone(),
            gpio_dirty: *gpio_dirty,
            current_tick: *current_tick,
            halted: *halted,
            halt_reason: halt_reason.clone(),
        })
    }

    pub fn from_state(state: crate::state::Rp2350State) -> Result<Self, mimop::state::StateError> {
        Self::from_state_with_rom(state, None)
    }

    pub fn from_state_with_rom(
        mut state: crate::state::Rp2350State,
        boot_rom: Option<&bootrom::BootRom>,
    ) -> Result<Self, mimop::state::StateError> {
        use mimop::state::StateError;
        let rom_mode = if let Some(expected) = state.boot_rom_sha256 {
            let expected_hex: String = expected.iter().map(|b| format!("{b:02x}")).collect();
            let rom = boot_rom.ok_or_else(|| {
                StateError::InvalidState(format!(
                    "RP2350 boot ROM SHA-256 {expected_hex} must be supplied to restore this state"
                ))
            })?;
            if rom.sha256() != expected {
                return Err(StateError::InvalidState(format!(
                    "RP2350 boot ROM SHA-256 mismatch: state requires {expected_hex}, supplied {}",
                    rom.sha256_hex()
                )));
            }
            if state.bus.rom().size() != 0
                || state.periph.qmi.is_none()
                || !state.periph.sysctrl.rom.rom_boot
                || !matches!(state.core0, CpuCore::Arm(_))
                || !matches!(state.core1, CpuCore::Arm(_))
                || !state.scs0.security_enabled()
                || !state.scs1.security_enabled()
                || rom.version() != crate::errata::Stepping::from(state.variant).bootrom_version()
            {
                return Err(StateError::InvalidState(
                    "RP2350 RomFlash state components".into(),
                ));
            }
            *state.bus.rom_mut() = mimop_rp_common::memory::FlatMemory::new(
                RP2350_MEMORY_MAP.rom_base,
                crate::bootrom::ROM_SIZE,
                true,
            );
            state
                .bus
                .rom_mut()
                .load(RP2350_MEMORY_MAP.rom_base, rom.bytes());
            bootrom::BootMode::RomFlash(rom.clone())
        } else {
            if state.periph.qmi.is_none()
                || state.periph.sysctrl.rom.rom_boot
                || !state.scs0.security_enabled()
                || !state.scs1.security_enabled()
            {
                return Err(StateError::InvalidState(
                    "RP2350 DirectElf state components".into(),
                ));
            }
            bootrom::BootMode::DirectElf
        };
        if !riscv::valid_core(&state.core0, 0, &state.errata)
            || !riscv::valid_core(&state.core1, 1, &state.errata)
        {
            return Err(StateError::InvalidState(
                "RP2350 Hazard3 configuration".into(),
            ));
        }
        let arch = ArchSel {
            core0: if matches!(state.core0, CpuCore::Arm(_)) {
                Arch::Arm
            } else {
                Arch::RiscV
            },
            core1: if matches!(state.core1, CpuCore::Arm(_)) {
                Arch::Arm
            } else {
                Arch::RiscV
            },
        };
        let config = state.errata.config(state.variant, crate::errata::ERRATA);
        let mut system = Self::with_arch_and_errata(arch, config)
            .map_err(|e| StateError::InvalidState(e.to_string()))?;
        if system.errata != state.errata
            || state.e19_watchdog_hang != state.errata.has(crate::errata::RP2350_E19)
        {
            return Err(StateError::InvalidState("RP2350 errata".into()));
        }
        system.variant = state.variant;
        system.boot_mode = rom_mode;
        system.image_loaded = state.image_loaded;
        system.errata = state.errata;
        system.e19_watchdog_hang = state.e19_watchdog_hang;
        system.core0 = state.core0;
        system.core1 = state.core1;
        system.bus = state.bus;
        system.periph = state.periph;
        system.periph.sio.e1 = system.errata.has(crate::errata::RP2350_E1);
        system.periph.e28 = system.errata.has(crate::errata::RP2350_E28);
        system.periph.e17 = system.errata.has(crate::errata::RP2350_E17);
        system.periph.e3 = system.errata.has(crate::errata::RP2350_E3);
        system.lenient_mmio = state
            .lenient_mmio
            .map(|state| {
                mimop_rp_common::lenient_mmio::from_state(
                    state,
                    crate::lenient_reset_values::RESET_VALUES,
                    crate::silicon_map::slave_for_address,
                )
            })
            .transpose()?
            .map(Box::new);
        system.dma = state.dma;
        system.nvic0 = state.nvic0;
        system.nvic1 = state.nvic1;
        system.scs0 = state.scs0;
        system.scs1 = state.scs1;
        system.mpu0 = state.mpu0;
        system.mpu1 = state.mpu1;
        system.fault_policy = state.fault_policy;
        system.lockup = state.lockup;
        system.core1_running = state.core1_running;
        system.wfe_sleeping = state.wfe_sleeping;
        system.wfi_sleeping = state.wfi_sleeping;
        system.irq_lines = state.irq_lines;
        system.boot_protocol = state.boot_protocol;
        system.boot_target = state.boot_target;
        system.rcp = state.rcp;
        system.global_monitor = state.global_monitor;
        system.resolved_gpio = state.resolved_gpio;
        system.resolved_gpio_hi = state.resolved_gpio_hi;
        system.gpio_dirty = state.gpio_dirty;
        system.batch_break = false;
        system.current_tick = state.current_tick;
        if !system.periph.sio.interrupts.valid(system.current_tick.0) {
            return Err(StateError::InvalidState("RP2350 SIO timer".into()));
        }
        if !system.periph.sio.tmds_valid() || !system.periph.sysctrl.clocks.hstx_valid() {
            return Err(StateError::InvalidState("RP2350 TMDS or HSTX clock".into()));
        }
        system.halted = state.halted;
        system.halt_reason = state.halt_reason;
        let map = RP2350_MEMORY_MAP;
        if system.bus.rom().size() != map.rom_size
            || system
                .periph
                .qmi
                .as_ref()
                .is_none_or(|q| q.flash_size(&system.bus) != q.flash.capacity)
            || system.bus.sram().size() != system.powered_ram().1
            || system.bus.rom().base() != map.rom_base
            || system.bus.xip().base() != map.xip_base
            || system.bus.sram().base() != system.powered_ram().0
            || !system.bus.rom().is_read_only()
            || !system.bus.xip().is_read_only()
            || system.bus.sram().is_read_only()
            || system.periph.io_bank0.pin_count() != GPIO_COUNT
            || system.periph.io_bank0.base() != IO_BANK0_BASE
            || system.periph.pwm.num_slices() != 12
            || system.periph.adc.layout()
                != match system.variant.package {
                    "QFN80" => AdcLayout::RP2350B,
                    _ => AdcLayout::RP2350A,
                }
            || system.periph.sysctrl.sysinfo != crate::sysctrl::Sysinfo::new(system.variant)
        {
            return Err(StateError::InvalidState("RP2350 state geometry".into()));
        }
        if let Some(qmi) = &system.periph.qmi {
            qmi.validate_restored(&system.bus)
                .map_err(StateError::InvalidState)?;
        }
        if let Some(q) = &mut system.periph.qmi {
            q.restrict_xip(
                &mut system.bus,
                system.periph.sysctrl.rom.accessctrl.restrict_xip(),
            );
        }
        mimop::state::RestoreState::validate_restored(&system.periph)?;
        mimop::state::RestoreState::validate_restored(&system.mpu0)?;
        mimop::state::RestoreState::validate_restored(&system.mpu1)?;
        mimop::state::RestoreState::validate_restored(&system.scs0.ns_mpu)?;
        mimop::state::RestoreState::validate_restored(&system.scs1.ns_mpu)?;
        for (core, scs) in [(&system.core0, &system.scs0), (&system.core1, &system.scs1)] {
            if let (CpuCore::Arm(state), Some(security)) = (core, &scs.security)
                && (!security.sau.valid_saved_state()
                    || security.context != state.security_context())
            {
                return Err(StateError::InvalidState("RP2350 security state".into()));
            }
        }
        mimop::state::RestoreState::validate_restored(&system.dma)?;
        mimop::state::RestoreState::rebuild_caches(&mut system.periph);
        mimop::state::RestoreState::rebuild_caches(&mut system.mpu0);
        mimop::state::RestoreState::rebuild_caches(&mut system.mpu1);
        mimop::state::RestoreState::rebuild_caches(&mut system.scs0.ns_mpu);
        mimop::state::RestoreState::rebuild_caches(&mut system.scs1.ns_mpu);
        mimop::state::RestoreState::rebuild_caches(&mut system.dma);
        if let Some(qmi) = &mut system.periph.qmi {
            qmi.set_timebase(system.periph.sysctrl.sys_clock.timebase());
        }
        system.periph.schedule_usb(system.current_tick.0);
        Ok(system)
    }

    /// Fork architectural state; host HSTX trace recording starts disabled in the copy.
    pub fn fork(&self) -> Result<Self, mimop::state::StateError> {
        let rom = match &self.boot_mode {
            bootrom::BootMode::RomFlash(rom) => Some(rom),
            bootrom::BootMode::DirectElf => None,
        };
        Self::from_state_with_rom(self.to_state()?, rom)
    }
}
