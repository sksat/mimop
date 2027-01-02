use super::*;

// The NVIC retains sampled levels. Reset and restore must re-establish
// every line before repend_held applies DDI 0403E B1.5.5.
#[derive(Clone, Default)]
pub(super) struct Dirty {
    pub(super) usb: bool,
    pub(super) exti: bool,
    pub(super) rcc: bool,
    pub(super) adc: bool,
    pub(super) dma: u8,
    pub(super) flash: bool,
    pub(super) links: u8,
    serial: u8,
    pub(super) tim: TimerSet,
}
impl Dirty {
    const USARTS: u8 = (1 << UsartId::ALL.len()) - 1;

    pub(super) fn usart(&mut self, id: UsartId) {
        self.serial |= 1 << id.index();
    }
    pub(super) fn all_usarts(&mut self) {
        self.serial |= Self::USARTS;
    }
    pub(super) fn links(&mut self) {
        self.links = 63;
    }

    pub(super) fn all() -> Self {
        Self {
            usb: true,
            exti: true,
            rcc: true,
            adc: true,
            dma: 3,
            flash: true,
            links: 63,
            serial: Self::USARTS,
            tim: TimerSet::ALL,
        }
    }
}
impl Stm32l476Bus {
    pub(crate) fn sample_flash(&mut self, nvic: &mut Nvic) {
        if std::mem::take(&mut self.dirty.flash) {
            nvic.set_line(4, self.programmer.irq());
        }
    }
    pub(crate) fn invalidate_lines(&mut self) {
        self.dirty = Dirty::all();
    }
    pub(crate) fn sample_io_lines(&mut self, nvic: &mut Nvic) {
        let dirty = std::mem::take(&mut self.dirty);
        if dirty.usb {
            for (i, high) in self.can.irqs(0).into_iter().enumerate() {
                nvic.set_line(19 + i, high);
            }
            nvic.set_line(67, self.usb_enabled() && self.usb.device.irq());
        }
        if dirty.exti {
            for irq in crate::nvic::irq::EXTI_GPIO
                .into_iter()
                .chain([1, 2, 3, 41, 64])
            {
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
                Six => nvic.set_line(
                    id.irq(),
                    pending(id) || self.rcc.gate(0x58, 29) && self.dac.irq(),
                ),
                _ => nvic.set_line(id.irq(), pending(id)),
            }
        }
        if dirty.adc {
            for (i, irq) in [61, 62, 63, 42].into_iter().enumerate() {
                nvic.set_line(irq, self.rcc.gate(0x60, 24) && self.dfsdm.irq(i));
            }
            nvic.set_line(
                18,
                self.adc_enabled() && (self.adc.irq(0) || self.adc.irq(1)),
            );
            nvic.set_line(47, self.adc_enabled() && self.adc.irq(2));
        }
        if dirty.dma != 0 {
            self.sample_dma(nvic, dirty.dma);
        }
        if dirty.serial != 0 {
            sample_lines(
                &crate::nvic::irq::USART,
                dirty.serial.into(),
                0,
                |i| {
                    let u = &self.usart[i];
                    let unmasked = self.exti.read(crate::exti::reg::IMR1) & u.id().exti_mask() != 0;
                    (!self.power.stopped() && u.irq_line()) || (unmasked && u.wake_irq())
                },
                |irq, high| nvic.set_line(irq, high),
            );
        }
        if dirty.links != 0 {
            self.sample_links(nvic, dirty.links);
        }
        if dirty.rcc {
            nvic.set_line(
                crate::nvic::irq::RCC,
                self.rcc.read(CIER) & self.rcc.read(CIFR) != 0,
            );
        }
    }
}
