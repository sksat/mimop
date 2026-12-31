use mimop::time::Tick;
use mimop_stm32f4::tim::{Tim, TimId, reg};
use proptest::prelude::*;
use proptest::test_runner::TestCaseResult;

proptest! {
    #[test]
    fn sr_flag_deadline_is_exclusive_even_when_dier_is_zero(
        psc in 0u32..16, arr in 1u32..64, ccr in 0u32..80,
        cnt in 0u32..64, dier in 0u32..32, cr1 in 0u32..16,
        divider in 1u64..5,
    ) {
        // RM0383 §13.4.5: UIF and CCxIF latch independently of DIER.
        let mut tim = Tim::new(TimId::Three);
        tim.set_clock(true, divider, Tick(0));
        tim.write(reg::PSC, psc, u32::MAX, Tick(0));
        tim.write(reg::ARR, arr, u32::MAX, Tick(0));
        tim.write(reg::CCR1, ccr, u32::MAX, Tick(0));
        tim.write(reg::EGR, 1, u32::MAX, Tick(0));
        tim.write(reg::SR, 0, u32::MAX, Tick(0));
        tim.write(reg::CNT, cnt.min(arr), u32::MAX, Tick(0));
        tim.write(reg::DIER, dier, u32::MAX, Tick(0));
        tim.write(reg::CR1, (cr1 & 0x0e) | 1, u32::MAX, Tick(0));
        let original = tim.peek(reg::SR);
        if let Some(due) = tim.flag_deadline().unwrap() {
            prop_assert!(due.0 > 0);
            let mut before = tim.clone();
            before.sync(Tick(due.0 - 1));
            prop_assert_eq!(before.peek(reg::SR), original);
            let mut at = tim;
            at.sync(due);
            prop_assert_ne!(at.peek(reg::SR), original);
        }
    }
}

#[derive(Clone)]
struct Reference {
    id: TimId,
    now: u64,
    divider: u64,
    clock_phase: u64,
    psc_phase: u32,
    cr1: u32,
    dier: u32,
    sr: u32,
    ccmr1: u32,
    cnt: u32,
    psc: u32,
    arr: u32,
    ccr: [u32; 2],
    active_psc: u32,
    active_arr: u32,
    active_ccr: [u32; 2],
    rcr: u32,
    repetition: u32,
}

impl Reference {
    fn new(id: TimId, divider: u64) -> Self {
        Self {
            id,
            now: 0,
            divider,
            clock_phase: 0,
            psc_phase: 0,
            cr1: 0,
            dier: 0,
            sr: 0,
            ccmr1: 0,
            cnt: 0,
            psc: 0,
            arr: if id == TimId::Five { u32::MAX } else { 65535 },
            ccr: [0; 2],
            active_psc: 0,
            active_arr: if id == TimId::Five { u32::MAX } else { 65535 },
            active_ccr: [0; 2],
            rcr: 0,
            repetition: 0,
        }
    }

    fn width(&self) -> u32 {
        if self.id == TimId::Five {
            u32::MAX
        } else {
            0xffff
        }
    }

    fn update(&mut self, software: bool) -> bool {
        if self.cr1 & 2 != 0 {
            return false;
        }
        if !software && self.id == TimId::One && self.repetition > 0 {
            self.repetition -= 1;
            return false;
        }
        self.active_psc = self.psc;
        self.active_arr = self.arr;
        self.active_ccr = self.ccr;
        self.repetition = self.rcr;
        if !software || self.cr1 & 4 == 0 {
            self.sr |= 1;
        }
        let stop = !software && self.cr1 & 8 != 0;
        if stop {
            self.cr1 &= !1;
        }
        (!software && self.dier & 1 != 0) || stop
    }

    fn step(&mut self) -> bool {
        self.now += 1;
        if self.cr1 & 1 == 0 {
            return false;
        }
        if self.active_arr == 0 {
            return false;
        }
        self.clock_phase += 1;
        if self.clock_phase < self.divider {
            return false;
        }
        self.clock_phase = 0;
        self.psc_phase += 1;
        if self.psc_phase <= self.active_psc {
            return false;
        }
        self.psc_phase = 0;
        let at_arr = self.cnt == self.active_arr;
        self.cnt = if at_arr {
            0
        } else {
            self.cnt.wrapping_add(1) & self.width()
        };
        let mut event = if at_arr { self.update(false) } else { false };
        for i in 0..2 {
            if self.ccmr1 >> (i * 8) & 3 == 0
                && (self.cnt == self.active_ccr[i]
                    || at_arr && self.active_ccr[i] > self.active_arr)
            {
                self.sr |= 1 << (i + 1);
                event |= self.dier & (1 << (i + 1)) != 0;
            }
        }
        event
    }

    fn advance(&mut self, now: u64) {
        while self.now < now {
            self.step();
        }
    }

    fn write(&mut self, op: u8, raw: u32) -> Option<(u32, u32)> {
        let pair = match op {
            0 => {
                self.psc = raw % 4;
                (reg::PSC, self.psc)
            }
            1 => {
                self.arr = raw % 9;
                if self.cr1 & 128 == 0 {
                    self.active_arr = self.arr;
                }
                (reg::ARR, self.arr)
            }
            2 | 3 => {
                let i = (op - 2) as usize;
                self.ccr[i] = if raw & 8 != 0 {
                    self.width() - raw % 3
                } else {
                    raw % 11
                };
                if self.ccmr1 & (1 << (i * 8 + 3)) == 0 {
                    self.active_ccr[i] = self.ccr[i];
                }
                (reg::CCR1 + i as u32 * 4, self.ccr[i])
            }
            4 => {
                self.cnt = if raw & 8 != 0 {
                    self.width() - raw % 3
                } else {
                    raw % 10
                };
                (reg::CNT, self.cnt)
            }
            5 => {
                let old = self.cr1;
                self.cr1 = raw & 0x8f;
                if old & 1 == 0 && self.cr1 & 1 != 0 {
                    self.clock_phase = 0;
                }
                if old & 128 != 0 && self.cr1 & 128 == 0 {
                    self.active_arr = self.arr;
                }
                (reg::CR1, self.cr1)
            }
            6 => {
                self.ccmr1 = (raw & 1) << 3 | (raw & 2) << 10;
                for i in 0..2 {
                    if self.ccmr1 & (1 << (i * 8 + 3)) == 0 {
                        self.active_ccr[i] = self.ccr[i];
                    }
                }
                (reg::CCMR1, self.ccmr1)
            }
            7 => {
                self.dier = raw & 7;
                (reg::DIER, self.dier)
            }
            8 => {
                let value = raw & 3;
                if value & 1 != 0 {
                    self.cnt = 0;
                    self.psc_phase = 0;
                    self.update(true);
                }
                if value & 2 != 0 {
                    self.sr |= 2;
                }
                (reg::EGR, value)
            }
            9 => {
                let value = raw & 7;
                self.sr &= value;
                (reg::SR, value)
            }
            10 => {
                if self.id == TimId::One {
                    self.rcr = raw % 3;
                    (reg::RCR, self.rcr)
                } else {
                    return None;
                }
            }
            11 => {
                let divider = [1, 2, 4][raw as usize % 3];
                if divider != self.divider {
                    self.clock_phase = 0;
                }
                self.divider = divider;
                return None;
            }
            _ => return None,
        };
        Some(pair)
    }
}

fn check_state(t: &mut Tim, r: &Reference) -> TestCaseResult {
    let at = Tick(r.now);
    prop_assert_eq!(t.read(reg::CNT, at), r.cnt);
    prop_assert_eq!(t.read(reg::SR, at) & 7, r.sr & 7);
    prop_assert_eq!(t.read(reg::CR1, at) & 1, r.cr1 & 1);
    Ok(())
}

fn check_deadline(t: &Tim, r: &Reference) -> TestCaseResult {
    let due = t.next_event();
    let mut future = r.clone();
    let horizon = due.map_or(256, |tick| (tick.0 - r.now).min(256));
    let mut first = None;
    for _ in 0..horizon {
        if future.step() && first.is_none() {
            first = Some(future.now);
        }
    }
    match due {
        Some(tick) if tick.0 - r.now <= 256 => prop_assert_eq!(first, Some(tick.0)),
        Some(_) | None => prop_assert_eq!(first, None),
    }
    Ok(())
}

proptest! {
    #[test]
    fn randomized_timer_matches_tick_reference(
        id_index in 0usize..3,
        divider_index in 0usize..3,
        operations in prop::collection::vec((0u64..13, 0u8..12, any::<u32>()), 1..70),
    ) {
        let id = [TimId::Nine, TimId::Five, TimId::One][id_index];
        let divider = [1, 2, 4][divider_index];
        let mut timer = Tim::new(id);
        let mut reference = Reference::new(id, divider);
        timer.set_clock(true, divider, Tick(0));
        for (span, op, raw) in operations {
            reference.advance(reference.now + span);
            timer.sync(Tick(reference.now));
            check_state(&mut timer, &reference)?;
            if op == 11 {
                reference.write(op, raw);
                timer.set_clock(true, reference.divider, Tick(reference.now));
            } else if let Some((register, value)) = reference.write(op, raw) {
                timer.write(register, value, !0, Tick(reference.now));
            }
            check_state(&mut timer, &reference)?;
            check_deadline(&timer, &reference)?;
            if let Some(due) = timer.next_event().filter(|due| due.0 > reference.now) {
                let at = Tick(reference.now + (raw as u64 % (due.0 - reference.now)));
                let expected_irq = timer.irq();
                let mut synced = timer.clone();
                synced.sync(at);
                prop_assert_eq!(synced.next_event(), Some(due));
                prop_assert_eq!(synced.irq(), expected_irq);
                let mut read_sr = timer.clone();
                read_sr.read(reg::SR, at);
                prop_assert_eq!(read_sr.next_event(), Some(due));
                prop_assert_eq!(read_sr.irq(), expected_irq);
                let mut read_cnt = timer.clone();
                read_cnt.read(reg::CNT, at);
                prop_assert_eq!(read_cnt.next_event(), Some(due));
                prop_assert_eq!(read_cnt.irq(), expected_irq);
            }
        }
    }
}
