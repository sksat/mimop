use super::*;

// The NVIC retains sampled levels. Reset and restore must re-establish
// every line before repend_held applies DDI 0403E B1.5.5.
#[derive(Clone, Default)]
pub(super) struct Dirty {
    pub(super) exti: bool,
    pub(super) rcc: bool,
    pub(super) dma: bool,
    pub(super) serial: [bool; 4],
    pub(super) tim: [bool; 6],
}
impl Dirty {
    pub(super) fn all() -> Self {
        Self {
            exti: true,
            rcc: true,
            dma: true,
            serial: [true; 4],
            tim: [true; 6],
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
        for id in TimId::ALL {
            if !dirty.tim[id.index()] {
                continue;
            }
            nvic.set_line(
                id.irq(),
                self.rcc.gate(APB1ENR1, id as u8) && self.tim(id).irq(),
            );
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
