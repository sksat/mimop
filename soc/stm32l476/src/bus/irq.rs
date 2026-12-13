use super::*;

// The NVIC retains sampled levels. Reset and restore must re-establish
// every line before repend_held applies DDI 0403E B1.5.5.
#[derive(Clone, Default)]
pub(super) struct Dirty {
    pub(super) exti: bool,
    pub(super) rcc: bool,
    pub(super) adc: bool,
    pub(super) dma: bool,
    pub(super) serial: [bool; 4],
    pub(super) tim: [bool; TimId::ALL.len()],
}
impl Dirty {
    pub(super) fn all() -> Self {
        Self {
            exti: true,
            rcc: true,
            adc: true,
            dma: true,
            serial: [true; 4],
            tim: [true; TimId::ALL.len()],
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
        let changed = |id: TimId| dirty.tim[id.index()];
        let pending = |id| self.timer_enabled(id) && self.tim(id).irq();
        for id in [Two, Three, Four, Five, Six, Seven] {
            if changed(id) {
                nvic.set_line(id.irq(), pending(id));
            }
        }
        // RM0351 interrupt vector table. Either source can keep a shared line high.
        for id in [One, Eight] {
            let shared = [Fifteen, Sixteen, Seventeen];
            if !(changed(id) || id == One && shared.into_iter().any(changed)) {
                continue;
            }
            let t = self.tim(id);
            let enabled = self.timer_enabled(id);
            let up = id.irq();
            for (i, active) in [t.break_irq(), t.update_irq(), t.trigger_commutation_irq()]
                .into_iter()
                .enumerate()
            {
                nvic.set_line(
                    up - 1 + i,
                    (enabled && active) || (id == One && pending(shared[i])),
                );
            }
            nvic.set_line(up + 2, enabled && t.compare_irq());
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
        if dirty.rcc {
            nvic.set_line(
                crate::nvic::irq::RCC,
                self.rcc.read(CIER) & self.rcc.read(CIFR) != 0,
            );
        }
    }
}
