//! Running ahead of the boards that are wired to this one.
//!
//! The levels of wired pins are known only up to the time that the other boards have reached.
//! Most of what a program does needs no newer ones. In particular the receiver of a UART shows
//! nothing of a frame before its stop bit, so the board can run for almost a frame at a time.
//! Edges that come in later are entered at their own time, and the result is the same as if all
//! boards had run in step.
use super::*;
use mimop::board_io::PadDrive;

/// Functions whose level can change inside an execution window: PWM, PIO0 and PIO1.
const FAST_OUTPUTS: [u8; 3] = [4, 6, 7];

impl Rp2040System {
    /// Run until `limit`, where the levels of `pins` are known before `known`. Ends early when
    /// the output on one of these pins changes, and before anything that needs an unknown level.
    pub fn run_ahead(&mut self, limit: Tick, pins: u32, known: Tick) {
        let drives = self.pad_drives(pins);
        let known_tick = self.periph.sys_clock.tick(known.0);
        self.effects.inputs_known_until = KnownUntil(known_tick);
        let mut backoff = 0u64;
        let mut retry_at = self.current_tick.0;
        while !self.halted {
            // The program may change the clock, and with it all of these ticks.
            let clock = &self.periph.sys_clock;
            let hz = clock.hz();
            let mut end = clock.tick(limit.0);
            let now = self.current_tick.0;
            let ahead = now >= known_tick;
            if !ahead {
                end = end.min(known_tick);
            } else if self.can_run_ahead(pins) {
                end = end.min(clock.tick(self.receivers_free_until(pins, known.0)));
            } else {
                break;
            }
            if let Some(bit) = self.next_serial_bit(pins) {
                end = end.min(clock.tick(bit));
            }
            if now >= end {
                break;
            }
            let end = Tick(end);
            if self.is_dormant() && self.wait_dormant(end) {
                continue;
            }
            let fast = FAST_OUTPUTS.iter().fold(0, |mask, &function| {
                mask | self.periph.io_bank0.func_mask(function) as u32
            });
            let windows = fast & pins == 0 && self.lenient_mmio.is_none();
            let gated = self.periph.clocks.off != 0 && self.gated_activity();
            let outputs = self.outputs();
            self.effects.wrote = false;
            // Nothing above changes before `end` unless core 0 writes a register or a frame starts.
            let calm = windows && !gated && self.only_core0_writes();
            loop {
                let mut ran = false;
                if windows && self.current_tick.0 >= retry_at {
                    ran = if gated {
                        self.gated_window(end).is_some()
                    } else {
                        self.try_batch::<false>(end).is_some()
                    };
                    backoff = if ran {
                        0
                    } else {
                        (backoff * 2).clamp(1, Self::MAX_WINDOW_BACKOFF)
                    };
                    retry_at = self.current_tick.0 + backoff;
                }
                if !ran {
                    if ahead {
                        self.step_ahead();
                    } else if self.step_awake().is_none() {
                        break;
                    }
                }
                if !calm
                    || self.effects.wrote
                    || self.effects.waits_for_input
                    || self.halted
                    || self.current_tick >= end
                    || outputs != self.outputs()
                {
                    break;
                }
            }
            if std::mem::take(&mut self.effects.waits_for_input)
                || self.pad_drives(pins) != drives
                || self.periph.sys_clock.hz() != hz
            {
                break;
            }
        }
        self.effects.inputs_known_until = KnownUntil::default();
    }

    /// Like `step_one` with core 1 off. Does nothing if the instruction needs an unknown level.
    fn step_ahead(&mut self) {
        self.profile.inc_total_steps();
        self.bus.reset_banks();
        if !self.core0.is_parked() && !self.pending_exception_entry[0] {
            self.step_cpu(0);
            if self.effects.waits_for_input {
                return;
            }
        }
        self.tick_tail();
    }

    /// Whether no one but core 0 can write a register, and no reset can come on its own.
    fn only_core0_writes(&self) -> bool {
        !self.core1.is_running()
            && !self.dma.has_active_channels()
            && self.periph.watchdog.deadline() == u64::MAX
    }

    fn outputs(&self) -> (u32, u32, [Option<u64>; 2]) {
        let (io, p) = (&self.resolved_gpio, &self.periph);
        (
            io.out(),
            io.oe(),
            [p.uart0.tx_frame_end(), p.uart1.tx_frame_end()],
        )
    }

    fn pad_drives(&self, pins: u32) -> [PadDrive; 30] {
        let (out, oe) = (self.resolved_gpio.out(), self.resolved_gpio.oe());
        let periph = &self.periph;
        let now = self.time().0;
        std::array::from_fn(|pin| {
            if pins & (1 << pin) == 0 {
                return PadDrive::Floating;
            }
            let uarts = [&periph.uart0, &periph.uart1];
            periph
                .io_bank0
                .pad_drive(pin as u8, out.into(), oe.into(), now, uarts)
        })
    }

    /// Whether nothing but the UART receivers and core 0 looks at the pins, and only core 0 can
    /// change that. [`StepEffects::allows`] holds its accesses back.
    fn can_run_ahead(&self, pins: u32) -> bool {
        let p = &self.periph;
        let io = &p.io_bank0;
        let passive = [2, 4, 5, 31].iter().fold(0, |m, &f| m | io.func_mask(f));
        // Exception frames in registers, and accesses to registers that do not exist, have no
        // way to wait.
        let stacks = [self.core0.cpu.sp_main, self.core0.cpu.sp_process];
        u64::from(pins) & !passive == 0
            && stacks.iter().all(|&sp| sp < 0x4000_0000)
            && self.lenient_mmio.is_none()
            && !self.core1.is_running()
            && !self.debug_halted[0]
            && !self.is_dormant()
            && p.clocks.off == 0
            && p.clocks.bus_until <= self.current_tick.0
            && !self.dma.has_active_channels()
            && pio_next_due(p) == u64::MAX
            && !p.pwm.has_enabled_b_pin_divmode()
            && !io.irq_enabled()
            && !io.modem_active()
            && !p.i2c_bus.wired()
            && p.strips.pins().all(|pin| pins & (1 << pin) == 0)
    }

    fn receivers_free_until(&self, pins: u32, known: u64) -> u64 {
        let p = &self.periph;
        [&p.uart0, &p.uart1]
            .into_iter()
            .enumerate()
            .filter(|(i, _)| p.io_bank0.rxd_pins(*i) & u64::from(pins) != 0)
            .map(|(_, uart)| uart.rx_line_free_until(known))
            .min()
            .unwrap_or(u64::MAX)
    }

    fn next_serial_bit(&self, pins: u32) -> Option<u64> {
        let p = &self.periph;
        let now = self.time().0;
        [&p.uart0, &p.uart1]
            .into_iter()
            .enumerate()
            .filter(|(i, _)| p.io_bank0.txd_pins(*i) & u64::from(pins) != 0)
            .filter_map(|(_, uart)| uart.next_tx_bit(now))
            .min()
    }

    /// Set the outside drive of the pins as of `at`, which is not in the future.
    pub fn set_gpio_drive_at(&mut self, mask: u32, level: u32, at: Tick) {
        if at >= self.time() {
            return self.set_gpio_drive(mask, level);
        }
        let tick = self.periph.sys_clock.tick(at.0);
        self.external_gpio_input = Drive {
            mask,
            level: level & mask,
        };
        self.merge_gpio_drives();
        let previous = self.gpio_pin_level();
        self.resolved_gpio
            .set_input(self.periph.io_bank0.pads.floating(previous.into()) as u32);
        self.enter_pin_levels(previous, tick);
        self.periph
            .spi_bus
            .pads(&self.periph.io_bank0, self.gpio_pin_level().into());
    }
}

impl StepEffects {
    /// Whether an access by core 0 at `tick` does not depend on a level that is still unknown.
    #[cold]
    pub(super) fn allows(&mut self, address: u32) -> bool {
        // GPIO_IN and the FIFO to core 1 are out. What a UART reports of its receiver comes
        // from whole frames; its control registers decide how a frame is read.
        let ok = match decode_mmio(address) {
            MmioRegion::Sio { offset } => !matches!(offset, 4 | 8 | 0x50..0x60),
            MmioRegion::Timer { .. } | MmioRegion::Ppb => true,
            MmioRegion::Uart { offset, .. } => matches!(offset, 0 | 0x18 | 0x38..=0x44),
            _ => false,
        };
        self.waits_for_input |= !ok;
        ok
    }
}
