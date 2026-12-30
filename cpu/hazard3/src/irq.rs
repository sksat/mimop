#[derive(Debug, Clone)]
pub(crate) struct IrqController {
    lines: u64,
    enable: u64,
    force: u64,
    priority: [u8; 52],
    by_priority: [u64; 16],
    num_irqs: usize,
    priority_mask: u8,
    context: u32,
    pub(crate) meip: bool,
    next: Option<(usize, u8)>,
}

impl IrqController {
    pub(crate) fn lines(&self) -> u64 {
        self.lines
    }
    pub(crate) fn new(num_irqs: u8, bits: u8) -> Self {
        let num_irqs = usize::from(num_irqs.min(52));
        let mut by_priority = [0; 16];
        by_priority[0] = (1u64 << num_irqs) - 1;
        Self {
            lines: 0,
            enable: 0,
            force: 0,
            priority: [0; 52],
            by_priority,
            num_irqs,
            priority_mask: 0xf & !(0xf >> bits.min(4)),
            context: 1 << 15,
            meip: false,
            next: None,
        }
    }
    fn refresh(&mut self) {
        self.meip = false;
        self.next = None;
        let active = (self.lines | self.force) & self.enable;
        let preempt = (self.context >> 16) & 31;
        let ppreempt = (self.context >> 24) & 15;
        for p in (0..16).rev() {
            let candidates = active & self.by_priority[p];
            if p as u32 >= preempt {
                self.meip |= candidates != 0;
            }
            if p as u32 >= ppreempt && self.next.is_none() && candidates != 0 {
                self.next = Some((candidates.trailing_zeros() as usize, p as u8));
            }
        }
    }
    pub(crate) fn set(&mut self, n: usize, level: bool) {
        if n >= self.num_irqs {
            return;
        }
        let bit = 1u64 << n;
        let lines = (self.lines & !bit) | if level { bit } else { 0 };
        if self.lines != lines {
            self.lines = lines;
            self.refresh();
        }
    }
    fn window(bits: u64, index: usize) -> u32 {
        if index >= 4 {
            0
        } else {
            ((bits >> (index * 16)) as u32 & 0xffff) << 16
        }
    }
    pub(crate) fn read(&self, addr: u16, raw: u32, mie: u32, clearts: bool) -> u32 {
        match addr {
            0xbe0 => Self::window(self.enable, (raw & 31) as usize),
            0xbe1 => Self::window(self.lines | self.force, (raw & 31) as usize),
            0xbe2 => Self::window(self.force, (raw & 31) as usize),
            0xbe3 => {
                let i = (raw & 127) as usize * 4;
                let mut v = 0;
                for j in 0..4 {
                    if i + j < self.num_irqs {
                        v |= u32::from(self.priority[i + j]) << (16 + 4 * j);
                    }
                }
                v
            }
            0xbe4 => self.next.map_or(1 << 31, |(n, _)| (n as u32) << 2),
            0xbe5 => {
                self.context
                    | if clearts {
                        (mie >> 4) & 8 | (mie >> 1) & 4
                    } else {
                        0
                    }
            }
            _ => 0,
        }
    }
    pub(crate) fn write(&mut self, addr: u16, value: u32, raw: u32) {
        let old_inputs = (self.enable, self.force, self.context & 0x0f1f_0000);
        let mut priority_changed = false;
        match addr {
            0xbe0 | 0xbe2 => {
                let i = (raw & 31) as usize;
                for j in 0..16 {
                    let n = i * 16 + j;
                    if n >= self.num_irqs {
                        continue;
                    }
                    let bit = 1u64 << n;
                    let array = if addr == 0xbe0 {
                        &mut self.enable
                    } else {
                        &mut self.force
                    };
                    *array = (*array & !bit) | if value & (1 << (16 + j)) != 0 { bit } else { 0 };
                }
            }
            0xbe3 => {
                let i = (raw & 127) as usize * 4;
                for j in 0..4 {
                    if i + j < self.num_irqs {
                        let n = i + j;
                        let priority = ((value >> (16 + 4 * j)) as u8 & 15) & self.priority_mask;
                        if self.priority[n] != priority {
                            let bit = 1u64 << n;
                            self.by_priority[usize::from(self.priority[n])] &= !bit;
                            self.by_priority[usize::from(priority)] |= bit;
                            self.priority[n] = priority;
                            priority_changed = true;
                        }
                    }
                }
            }
            0xbe4 if value & 1 != 0 => {
                let preempt = self.next.map_or(16, |(_, p)| {
                    u32::from(p) + (1 << (4 - self.priority_mask.count_ones()))
                });
                self.context = (self.context & !0x001f_9ff0)
                    | (preempt << 16)
                    | self.next.map_or(1 << 15, |(n, _)| (n as u32) << 4);
            }
            0xbe5 => {
                let priority_mask = u32::from(self.priority_mask);
                self.context = value
                    & (0x0010_9ff1
                        | (priority_mask << 16)
                        | (priority_mask << 24)
                        | (priority_mask << 28));
            }
            _ => {}
        }
        if priority_changed || old_inputs != (self.enable, self.force, self.context & 0x0f1f_0000) {
            self.refresh();
        }
    }
    pub(crate) fn next_irq(&self) -> Option<usize> {
        self.next.map(|(n, _)| n)
    }
    /// Clears the force bit of the IRQ that a MEINEXT read returned
    /// (hazard3_irq_ctrl.v:117-120); `n` is sampled before any CSR write.
    pub(crate) fn claim_read(&mut self, n: Option<usize>) {
        if let Some(n) = n {
            let bit = 1u64 << n;
            if self.force & bit != 0 {
                self.force &= !bit;
                self.refresh();
            }
        }
    }
    pub(crate) fn trap(&mut self, external: bool) {
        let old_thresholds = self.context & 0x0f1f_0000;
        if external {
            let preempt = self.next.map_or(16, |(_, p)| {
                u32::from(p) + (1 << (4 - self.priority_mask.count_ones()))
            });
            self.context = (self.context & !0xff1f_0001)
                | (((self.context >> 24) & 15) << 28)
                | (((self.context >> 16) & 15) << 24)
                | (preempt << 16)
                | 1;
        } else {
            self.context &= !1;
        }
        if external && old_thresholds != self.context & 0x0f1f_0000 {
            self.refresh();
        }
    }
    pub(crate) fn mret(&mut self) {
        let restore = self.context & 1 != 0;
        let old_thresholds = self.context & 0x0f1f_0000;
        self.context &= !1;
        if restore {
            self.context = (self.context & !0xff1f_0000)
                | (((self.context >> 28) & 15) << 24)
                | (((self.context >> 24) & 15) << 16);
        }
        if restore && old_thresholds != self.context & 0x0f1f_0000 {
            self.refresh();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::IrqController;
    use proptest::prelude::*;

    fn reference(c: &IrqController) -> (bool, Option<(usize, u8)>) {
        let active = (c.lines | c.force) & c.enable;
        let preempt = (c.context >> 16) & 31;
        let ppreempt = (c.context >> 24) & 15;
        let mut meip = false;
        let mut next = None;
        for (n, &pri) in c.priority.iter().enumerate().take(c.num_irqs) {
            if active & (1u64 << n) == 0 {
                continue;
            }
            meip |= u32::from(pri) >= preempt;
            if u32::from(pri) >= ppreempt && next.is_none_or(|(_, best)| pri > best) {
                next = Some((n, pri));
            }
        }
        (meip, next)
    }

    proptest! {
        #[test]
        fn incremental_state_matches_reference(
            ops in proptest::collection::vec((0u8..10, any::<u32>(), any::<u32>()), 1..500)
        ) {
            for bits in [1, 2, 3, 4] {
                let mut c = IrqController::new(52, bits);
                for (kind, a, b) in &ops {
                    match kind {
                        0 => c.set((*a as usize) % 56, b & 1 != 0),
                        1 => c.write(0xbe0, *b, a % 5),
                        2 => c.write(0xbe2, *b, a % 5),
                        3 => c.write(0xbe3, *b, a % 15),
                        4 => c.write(0xbe5, *b, 0),
                        5 => c.write(0xbe4, *b | 1, 0),
                        6 => c.trap(true),
                        7 => c.trap(false),
                        8 => c.mret(),
                        _ => c.claim_read(c.next_irq()),
                    }
                    prop_assert_eq!((c.meip, c.next), reference(&c));
                    for n in 0..c.num_irqs {
                        prop_assert_ne!(c.by_priority[usize::from(c.priority[n])] & (1u64 << n), 0);
                    }
                }
            }
        }
    }

    #[test]
    fn context_preempt_write_masks_priority_bits_and_refreshes_meip() {
        let mut c = IrqController::new(52, 2);
        c.write(0xbe0, 1 << 16, 0);
        c.write(0xbe3, 4 << 16, 0);
        c.set(0, true);
        c.write(0xbe5, 8 << 16, 0);
        assert!(!c.meip);
        c.write(0xbe5, (5 << 16) | (5 << 24) | (5 << 28), 0);
        assert_eq!((c.context >> 16) & 31, 4);
        assert_eq!((c.context >> 24) & 15, 4);
        assert_eq!((c.context >> 28) & 15, 4);
        assert!(c.meip);
    }

    #[test]
    fn equal_priority_uses_lower_irq_even_when_asserted_later() {
        // hazard3_irq_ctrl.v:227: TIEBREAK_HIGHEST_WINS is zero.
        let mut c = IrqController::new(52, 4);
        c.write(0xbe0, (1 << 19) | (1 << 23), 0);
        c.write(0xbe3, 7 << 28, 0);
        c.write(0xbe3, 7 << 28, 1);
        c.set(7, true);
        assert_eq!(c.next, Some((7, 7)));
        c.set(3, true);
        assert_eq!(c.next, Some((3, 7)));
    }

    #[test]
    fn forced_irqs_follow_priority_then_clear_on_claim() {
        // Hazard3 test/sim/sw_testcases/irq_force.c: MEIFA drives MEIPA and MEINEXT claim clears force.
        let mut c = IrqController::new(52, 4);
        c.write(0xbe0, 0xffff_0000, 0);
        c.write(0xbe2, (1 << 20) | (1 << 22), 0);
        c.write(0xbe3, (2 << 16) | (9 << 24), 1);
        assert_eq!(c.read(0xbe1, 0, 0, false) & 0x0050_0000, 0x0050_0000);
        assert_eq!(c.next, Some((6, 9)));
        c.claim_read(c.next_irq());
        assert_eq!(c.next, Some((4, 2)));
        c.claim_read(c.next_irq());
        assert_eq!(c.next, None);
    }

    #[test]
    fn each_higher_priority_preempts_and_context_unwinds() {
        // Hazard3 test/sim/sw_testcases/irq_preempt_set_in_irq.c: handlers nest through all priorities.
        let mut c = IrqController::new(52, 4);
        c.write(0xbe0, 0xffff_0000, 0);
        for group in 0..4 {
            let priorities = (0..4).fold(0, |v, slot| v | ((group * 4 + slot) << (16 + slot * 4)));
            c.write(0xbe3, priorities, group);
        }
        let mut saved = Vec::new();
        for n in 0..16 {
            c.set(n, true);
            assert_eq!(c.next, Some((n, n as u8)));
            assert!(c.meip);
            c.trap(true);
            saved.push(c.context);
            c.write(0xbe4, 1, 0);
            assert_eq!((c.context >> 16) & 31, n as u32 + 1);
            assert!(!c.meip);
        }
        for n in (0..16).rev() {
            c.set(n, false);
            c.write(0xbe5, saved.pop().unwrap(), 0);
            c.mret();
            assert_eq!((c.context >> 16) & 31, n as u32);
        }
        assert_eq!(c.next, None);
    }
}
