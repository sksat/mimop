//! G0 EXTI GPIO edge and pending model (RM0444 EXTI chapter).

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Exti {
    rtsr: u32,
    ftsr: u32,
    rpr: u32,
    fpr: u32,
    exticr: [u32; 4],
    imr: u32,
    emr: u32,
    prev: [u16; 5],
    direct: u32,
    event: bool,
}
impl Default for Exti {
    fn default() -> Self {
        Self::new()
    }
}
impl Exti {
    pub(super) fn rtc_active(&self) -> bool {
        self.direct != 0
    }
    pub(super) fn wake_event(&mut self, i: usize) {
        self.event |= self.emr & (1 << [25, 26, 28][i]) != 0;
    }
    pub fn new() -> Self {
        Self {
            rtsr: 0,
            ftsr: 0,
            rpr: 0,
            fpr: 0,
            exticr: [0; 4],
            imr: 0xfff8_0000,
            emr: 0,
            prev: [0; 5],
            direct: 0,
            event: false,
        }
    }
    pub fn read(&self, o: u32) -> u32 {
        match o {
            0 => self.rtsr,
            4 => self.ftsr,
            8 => 0,
            12 => self.rpr,
            16 => self.fpr,
            0x60..=0x6c if o & 3 == 0 => self.exticr[((o - 0x60) / 4) as usize],
            0x80 => self.imr,
            0x84 => self.emr,
            _ => 0,
        }
    }
    pub fn write(&mut self, o: u32, value: u32, lanes: u32) {
        let merge = |old, mask| mimop_stm32_common::ip::merge(old, value, lanes, mask);
        match o {
            0 => self.rtsr = merge(self.rtsr, 0x7ffff),
            4 => self.ftsr = merge(self.ftsr, 0x7ffff),
            8 => {
                let set = value & lanes & 0x7ffff;
                self.rpr |= set;
                self.event |= set & self.emr != 0;
            }
            12 => {
                self.rpr &= !(value & lanes & 0x7ffff);
            }
            16 => self.fpr &= !(value & lanes & 0x7ffff),
            0x60..=0x6c if o & 3 == 0 => {
                let i = ((o - 0x60) / 4) as usize;
                self.exticr[i] = merge(self.exticr[i], u32::MAX);
            }
            0x80 => self.imr = merge(self.imr, 0xffff_ffff),
            0x84 => self.emr = merge(self.emr, 0xfeaf_ffff),
            _ => {}
        }
    }
    /// Edges of the configurable lines that do not come from a pad.
    pub(crate) fn internal(&mut self, old: u32, new: u32) {
        let rise = !old & new & self.rtsr;
        let fall = old & !new & self.ftsr;
        self.rpr |= rise;
        self.fpr |= fall;
        self.event |= (rise | fall) & self.emr != 0;
    }
    pub(crate) fn pvd_irq(&self) -> bool {
        (self.rpr | self.fpr) & self.imr & (1 << 16) != 0
    }
    pub(crate) fn comp_irq(&self) -> bool {
        (self.rpr | self.fpr) & self.imr & 0x60000 != 0
    }
    pub fn sample(&mut self, levels: [u16; 5]) -> u32 {
        self.sample_with_edges(levels, |_, _| {})
    }
    pub(crate) fn sample_with_edges(
        &mut self,
        levels: [u16; 5],
        mut on_edge: impl FnMut(u8, bool),
    ) -> u32 {
        let mut edge = 0;
        for pin in 0..16 {
            let port = (self.exticr[pin / 4] >> ((pin % 4) * 8)) & 15;
            let index = match port {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 3,
                5 => 4,
                _ => continue,
            };
            let bit = 1u16 << pin;
            let was = self.prev[index] & bit != 0;
            let now = levels[index] & bit != 0;
            if pin == 9 && now && !was {
                edge |= 4;
            }
            if was != now {
                on_edge(pin as u8, now);
            }
            if pin == 11 {
                edge |= mimop_stm32_common::ip::tim::trgo::pad_edge(was, now);
            }
            if now && !was && self.rtsr & u32::from(bit) != 0 {
                self.rpr |= u32::from(bit);
                self.event |= self.emr & u32::from(bit) != 0;
            }
            if was && !now && self.ftsr & u32::from(bit) != 0 {
                self.fpr |= u32::from(bit);
                self.event |= self.emr & u32::from(bit) != 0;
            }
        }
        self.prev = levels;
        edge
    }
    pub(crate) fn direct_rtc(&mut self, lines: u32) -> bool {
        self.event |= lines & !self.direct & self.emr != 0;
        self.direct = lines;
        self.imr & lines != 0
    }
    pub fn irq_lines(&self) -> [bool; 3] {
        let pending = (self.rpr | self.fpr) & self.imr;
        [pending & 3 != 0, pending & 12 != 0, pending & 0xfff0 != 0]
    }
    pub fn take_event(&mut self) -> bool {
        std::mem::take(&mut self.event)
    }
    pub fn set_previous(&mut self, levels: [u16; 5]) {
        self.prev = levels;
    }
}
