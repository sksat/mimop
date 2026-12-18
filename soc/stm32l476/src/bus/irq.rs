use super::*;

// The NVIC retains sampled levels. Reset and restore must re-establish
// every line before repend_held applies DDI 0403E B1.5.5.
#[derive(Clone, Default)]
pub(super) struct Dirty {
    pub(super) exti: bool,
    pub(super) rcc: bool,
    pub(super) adc: bool,
    pub(super) dma: bool,
    pub(super) links: bool,
    pub(super) serial: [bool; 4],
    pub(super) tim: TimerSet,
}
impl Dirty {
    pub(super) fn all() -> Self {
        Self {
            exti: true,
            rcc: true,
            adc: true,
            dma: true,
            links: true,
            serial: [true; 4],
            tim: TimerSet::ALL,
        }
    }
}
impl Stm32l476Bus {
    pub(crate) fn invalidate_lines(&mut self) {
        self.dirty = Dirty::all();
    }
    pub(crate) fn sample_io_lines(&mut self, nvic: &mut Nvic) {
        let dirty = std::mem::take(&mut self.dirty);
        if dirty.exti {
            for irq in crate::nvic::irq::EXTI_GPIO {
                nvic.set_line(irq, self.exti_irq(irq));
            }
        }
        use TimId::*;
        let pending = |id| self.timer_cache.enabled.contains(id) && self.tim(id).irq();
        // TIM15..17 each share one of TIM1's vectors (RM0351 interrupt table).
        for id in dirty.tim {
            match id {
                One | Eight => {
                    let t = self.tim(id);
                    let enabled = self.timer_cache.enabled.contains(id);
                    let up = id.irq();
                    for (i, active) in [t.break_irq(), t.update_irq(), t.trigger_commutation_irq()]
                        .into_iter()
                        .enumerate()
                    {
                        nvic.set_line(
                            up - 1 + i,
                            (enabled && active)
                                || (id == One && pending([Fifteen, Sixteen, Seventeen][i])),
                        );
                    }
                    nvic.set_line(up + 2, enabled && t.compare_irq());
                }
                Fifteen | Sixteen | Seventeen => {
                    if dirty.tim.contains(One) {
                        continue;
                    }
                    let t = self.tim(One);
                    let shared = self.timer_cache.enabled.contains(One)
                        && match id {
                            Fifteen => t.break_irq(),
                            Sixteen => t.update_irq(),
                            _ => t.trigger_commutation_irq(),
                        };
                    nvic.set_line(id.irq(), shared || pending(id));
                }
                _ => nvic.set_line(id.irq(), pending(id)),
            }
        }
        if dirty.adc {
            nvic.set_line(
                18,
                self.adc_enabled() && (self.adc.irq(0) || self.adc.irq(1)),
            );
            nvic.set_line(47, self.adc_enabled() && self.adc.irq(2));
        }
        if dirty.dma {
            self.sample_dma(nvic);
        }
        for (u, irq) in self.usart.iter().zip(crate::nvic::irq::USART) {
            if !dirty.serial[u.id().index()] {
                continue;
            }
            let unmasked = self.exti.read(crate::exti::reg::IMR1) & u.id().exti_mask() != 0;
            nvic.set_line(
                irq,
                (!self.power.stopped() && u.irq_line()) || (unmasked && u.wake_irq()),
            );
        }
        if dirty.links {
            self.sample_links(nvic);
        }
        if dirty.rcc {
            nvic.set_line(
                crate::nvic::irq::RCC,
                self.rcc.read(CIER) & self.rcc.read(CIFR) != 0,
            );
        }
    }
}
