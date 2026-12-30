/// Low-overhead profiling counters for emulation hotpath instrumentation.
///
/// All fields are `u64` to avoid overflow in long-running sessions.
/// Gated behind the `profile` feature — when disabled, the struct still
/// exists but all increment methods compile to no-ops (zero overhead).
#[derive(Debug, Clone, Default)]
pub struct ProfileCounters {
    /// Start tick, resolve count, and post-PIO resolves of a lazy PWM window.
    #[cfg(feature = "profile")]
    lazy_pwm_window: Option<(u64, u64, u64)>,
    /// Total scheduler steps (calls to `step_one()`).
    #[cfg(feature = "profile")]
    pub total_steps: u64,
    /// CPU instruction executions.
    #[cfg(feature = "profile")]
    pub cpu_steps: u64,
    /// Bus read operations (all widths).
    #[cfg(feature = "profile")]
    pub bus_reads: u64,
    /// Bus write operations (all widths).
    #[cfg(feature = "profile")]
    pub bus_writes: u64,
    /// GPIO resolve passes (30-pin loop).
    #[cfg(feature = "profile")]
    pub gpio_resolves: u64,
    /// IRQ pending checks.
    #[cfg(feature = "profile")]
    pub irq_checks: u64,
    /// IRQ entries (interrupt actually taken).
    #[cfg(feature = "profile")]
    pub irq_entries: u64,
    /// Timer post-settle re-steps.
    #[cfg(feature = "profile")]
    pub timer_settles: u64,
    /// CPU stall events. Incremented in two situations:
    /// 1. A CPU instruction was rolled back due to losing SRAM bank
    ///    arbitration against another master in the same tick.
    /// 2. A CPU's exception-entry attempt was deferred to the next tick
    ///    because the 8-word stack frame would have hit a bank already
    ///    owned by another master.
    ///
    /// Both cases represent "this core lost a tick of forward progress to
    /// bus arbitration", which is the semantic the counter exists to track.
    #[cfg(feature = "profile")]
    pub cpu_stalls: u64,
    /// DMA transfers deferred due to SRAM bank contention.
    #[cfg(feature = "profile")]
    pub dma_stalls: u64,
}

impl ProfileCounters {
    pub fn new() -> Self {
        Self::default()
    }

    /// Reset all counters to zero.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Return counters as a JSON string.
    ///
    /// When the `profile` feature is disabled, all values are 0.
    pub fn to_json(&self) -> String {
        #[cfg(feature = "profile")]
        {
            format!(
                concat!(
                    "{{",
                    "\"total_steps\":{},",
                    "\"cpu_steps\":{},",
                    "\"bus_reads\":{},",
                    "\"bus_writes\":{},",
                    "\"gpio_resolves\":{},",
                    "\"irq_checks\":{},",
                    "\"irq_entries\":{},",
                    "\"timer_settles\":{},",
                    "\"cpu_stalls\":{},",
                    "\"dma_stalls\":{}",
                    "}}"
                ),
                self.total_steps,
                self.cpu_steps,
                self.bus_reads,
                self.bus_writes,
                self.gpio_resolves,
                self.irq_checks,
                self.irq_entries,
                self.timer_settles,
                self.cpu_stalls,
                self.dma_stalls,
            )
        }
        #[cfg(not(feature = "profile"))]
        {
            "{\"total_steps\":0,\"cpu_steps\":0,\"bus_reads\":0,\"bus_writes\":0,\"gpio_resolves\":0,\"irq_checks\":0,\"irq_entries\":0,\"timer_settles\":0,\"cpu_stalls\":0,\"dma_stalls\":0}".to_string()
        }
    }

    #[inline(always)]
    pub fn inc_total_steps(&mut self) {
        #[cfg(feature = "profile")]
        {
            self.total_steps += 1;
        }
    }

    #[inline(always)]
    pub fn add_total_steps(&mut self, n: u64) {
        let _ = n;
        #[cfg(feature = "profile")]
        {
            self.total_steps += n;
        }
    }

    #[inline(always)]
    pub fn inc_cpu_steps(&mut self) {
        #[cfg(feature = "profile")]
        {
            self.cpu_steps += 1;
        }
    }

    #[inline(always)]
    pub fn add_cpu_steps(&mut self, n: u64) {
        let _ = n;
        #[cfg(feature = "profile")]
        {
            self.cpu_steps += n;
        }
    }

    #[inline(always)]
    pub fn inc_bus_reads(&mut self) {
        #[cfg(feature = "profile")]
        {
            self.bus_reads += 1;
        }
    }

    #[inline(always)]
    pub fn add_bus_reads(&mut self, n: u64) {
        let _ = n;
        #[cfg(feature = "profile")]
        {
            self.bus_reads += n;
        }
    }

    #[inline(always)]
    pub fn inc_bus_writes(&mut self) {
        #[cfg(feature = "profile")]
        {
            self.bus_writes += 1;
        }
    }

    #[inline(always)]
    pub fn inc_gpio_resolves(&mut self) {
        self.add_gpio_resolves(1);
    }

    #[inline(always)]
    #[cfg_attr(not(feature = "profile"), allow(unused_variables))]
    pub fn add_gpio_resolves(&mut self, n: u64) {
        #[cfg(feature = "profile")]
        {
            self.gpio_resolves += n;
        }
    }

    /// Record the start of a window whose PWM will dirty every quiet tick.
    #[inline]
    pub fn begin_lazy_pwm_resolves(&mut self, tick: u64) {
        let _ = tick;
        #[cfg(feature = "profile")]
        {
            debug_assert!(self.lazy_pwm_window.is_none());
            self.lazy_pwm_window = Some((tick, self.gpio_resolves, 0));
        }
    }

    /// A post-PIO resolve does not cover the reference PWM resolve.
    #[inline]
    pub fn lazy_pwm_pio_post_resolve(&mut self) {
        self.lazy_pwm_pio_post_resolves(1);
    }

    #[inline]
    #[cfg_attr(not(feature = "profile"), allow(unused_variables))]
    pub fn lazy_pwm_pio_post_resolves(&mut self, count: u64) {
        #[cfg(feature = "profile")]
        if let Some((_, _, extra)) = &mut self.lazy_pwm_window {
            *extra += count;
        }
    }

    /// Account through the last completed quiet tick, before any full tail.
    #[inline]
    pub fn end_lazy_pwm_resolves(&mut self, tick: u64) {
        let _ = tick;
        #[cfg(feature = "profile")]
        {
            if let Some((start, before, extra)) = self.lazy_pwm_window.take() {
                let ticks = tick - start;
                let counted = self.gpio_resolves - before - extra;
                debug_assert!(counted <= ticks);
                self.gpio_resolves += ticks - counted;
            }
        }
    }

    #[inline(always)]
    pub fn inc_irq_checks(&mut self) {
        #[cfg(feature = "profile")]
        {
            self.irq_checks += 1;
        }
    }

    #[inline(always)]
    pub fn add_irq_checks(&mut self, n: u64) {
        let _ = n;
        #[cfg(feature = "profile")]
        {
            self.irq_checks += n;
        }
    }

    #[inline(always)]
    pub fn inc_irq_entries(&mut self) {
        #[cfg(feature = "profile")]
        {
            self.irq_entries += 1;
        }
    }

    #[inline(always)]
    pub fn inc_timer_settles(&mut self) {
        #[cfg(feature = "profile")]
        {
            self.timer_settles += 1;
        }
    }

    #[inline(always)]
    pub fn add_timer_settles(&mut self, n: u64) {
        let _ = n;
        #[cfg(feature = "profile")]
        {
            self.timer_settles += n;
        }
    }

    #[inline(always)]
    pub fn inc_cpu_stalls(&mut self) {
        #[cfg(feature = "profile")]
        {
            self.cpu_stalls += 1;
        }
    }

    #[inline(always)]
    pub fn inc_dma_stalls(&mut self) {
        #[cfg(feature = "profile")]
        {
            self.dma_stalls += 1;
        }
    }
}

impl core::fmt::Display for ProfileCounters {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        #[cfg(feature = "profile")]
        {
            writeln!(f, "total_steps:    {}", self.total_steps)?;
            writeln!(f, "cpu_steps:      {}", self.cpu_steps)?;
            writeln!(f, "bus_reads:      {}", self.bus_reads)?;
            writeln!(f, "bus_writes:     {}", self.bus_writes)?;
            writeln!(f, "gpio_resolves:  {}", self.gpio_resolves)?;
            writeln!(f, "irq_checks:     {}", self.irq_checks)?;
            writeln!(f, "irq_entries:    {}", self.irq_entries)?;
            writeln!(f, "timer_settles:  {}", self.timer_settles)?;
            writeln!(f, "cpu_stalls:     {}", self.cpu_stalls)?;
            write!(f, "dma_stalls:     {}", self.dma_stalls)?;
        }
        #[cfg(not(feature = "profile"))]
        {
            write!(f, "(profiling disabled — rebuild with `profile` feature)")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_zero() {
        let c = ProfileCounters::new();
        #[cfg(feature = "profile")]
        {
            assert_eq!(c.total_steps, 0);
            assert_eq!(c.cpu_steps, 0);
            assert_eq!(c.bus_reads, 0);
            assert_eq!(c.bus_writes, 0);
            assert_eq!(c.gpio_resolves, 0);
            assert_eq!(c.irq_checks, 0);
            assert_eq!(c.irq_entries, 0);
            assert_eq!(c.timer_settles, 0);
            assert_eq!(c.cpu_stalls, 0);
            assert_eq!(c.dma_stalls, 0);
        }
        let _ = c;
    }

    #[test]
    fn reset_clears_all() {
        let mut c = ProfileCounters::new();
        c.inc_total_steps();
        c.inc_cpu_steps();
        c.inc_bus_reads();
        c.reset();
        #[cfg(feature = "profile")]
        {
            assert_eq!(c.total_steps, 0);
            assert_eq!(c.cpu_steps, 0);
            assert_eq!(c.bus_reads, 0);
        }
        let _ = c;
    }

    #[test]
    #[cfg(feature = "profile")]
    fn display_format() {
        let c = ProfileCounters {
            total_steps: 1000,
            cpu_steps: 1000,
            bus_reads: 3000,
            bus_writes: 500,
            gpio_resolves: 1000,
            irq_checks: 1000,
            irq_entries: 2,
            timer_settles: 1000,
            cpu_stalls: 5,
            dma_stalls: 3,
            ..ProfileCounters::new()
        };
        let s = c.to_string();
        assert!(s.contains("total_steps:    1000"));
        assert!(s.contains("bus_reads:      3000"));
    }

    #[test]
    fn increment_methods() {
        let mut c = ProfileCounters::new();
        c.inc_total_steps();
        c.inc_cpu_steps();
        c.inc_bus_reads();
        c.inc_bus_writes();
        c.inc_gpio_resolves();
        c.inc_irq_checks();
        c.inc_irq_entries();
        c.inc_timer_settles();
        c.inc_cpu_stalls();
        c.inc_dma_stalls();
        #[cfg(feature = "profile")]
        {
            assert_eq!(c.total_steps, 1);
            assert_eq!(c.cpu_steps, 1);
            assert_eq!(c.bus_reads, 1);
            assert_eq!(c.bus_writes, 1);
            assert_eq!(c.gpio_resolves, 1);
            assert_eq!(c.irq_checks, 1);
            assert_eq!(c.irq_entries, 1);
            assert_eq!(c.timer_settles, 1);
            assert_eq!(c.cpu_stalls, 1);
            assert_eq!(c.dma_stalls, 1);
        }
        let _ = c;
    }
}
