//! RM0433 Tables 212 and 213.
use super::*;
use crate::tim::{Tim, TimId::*};
use mimop_stm32_common::ip::tim::trgo::{Edges, Source};
// RM0433 Table 252. The boolean selects the injected EXTI15 pad.
fn filter_source(sel: u32) -> (usize, Source) {
    use Source::*;
    (
        usize::from(sel == 25),
        match sel {
            0 => Trgo(Tim1 as usize),
            1 => Trgo2(Tim1 as usize),
            2 => Trgo(Tim8 as usize),
            3 => Trgo2(Tim8 as usize),
            4 => Trgo(Tim3 as usize),
            5 => Trgo(Tim4 as usize),
            6 => Cc(Tim16 as usize, 0),
            7 => Trgo(Tim6 as usize),
            8 => Trgo(Tim7 as usize),
            9 => Hrtim(0),
            10 => Hrtim(2),
            26..=28 => Lptim(sel as usize - 26),
            _ => Exti11,
        },
    )
}
impl Unit {
    fn selection(&self, j: usize) -> u32 {
        if j == 0 {
            field(self.r[CFGR], EXTSEL)
        } else {
            field(self.r[JSQR], JEXTSEL)
        }
    }
    pub(super) fn source(&self, j: usize) -> Result<Source, &'static str> {
        use Source::*;
        // Exti11 represents the external pin slot, EXTI15 for JSQR.
        let cc = |t, ch| Cc(t as usize, ch);
        let tr = |t| Trgo(t as usize);
        Ok(match (j, self.selection(j)) {
            (0, k @ 0..=2) => cc(Tim1, k as usize),
            (0, 3) => cc(Tim2, 1),
            (0, 4) => tr(Tim3),
            (0, 5) => cc(Tim4, 3),
            (_, 6) => Exti11,
            (0, 7) => tr(Tim8),
            (0, 9) => tr(Tim1),
            (0, 11) => tr(Tim2),
            (0, 12) => tr(Tim4),
            (0, 13) => tr(Tim6),
            (0, 14) => tr(Tim15),
            (0, 15) => cc(Tim3, 3),
            (1, 0) => tr(Tim1),
            (1, 1) => cc(Tim1, 3),
            (1, 2) => tr(Tim2),
            (1, 3) => cc(Tim2, 0),
            (1, 4) => cc(Tim3, 3),
            (1, 5) => tr(Tim4),
            (1, 7) => cc(Tim8, 3),
            (1, 9) => tr(Tim8),
            (1, 11) => cc(Tim3, 2),
            (1, 12) => tr(Tim3),
            (1, 13) => cc(Tim3, 0),
            (1, 14) => tr(Tim6),
            (1, 15) => tr(Tim15),
            (0, 8) | (1, 10) => Trgo2(Tim8 as usize),
            (0, 10) | (1, 8) => Trgo2(Tim1 as usize),
            (_, k @ 16..=17) => Hrtim(2 * (k as usize - 16) + j),
            (_, k @ 18..=20) => Lptim((k - 18) as usize),
            _ => return Err("reserved ADC trigger"),
        })
    }
    fn armed(&self, j: usize) -> Option<Source> {
        (self.r[CR] & START[j] != 0 && self.external(j) && self.accepts(j))
            .then(|| self.source(j).ok())
            .flatten()
    }
}
impl Adc {
    fn sources(&self) -> impl Iterator<Item = Source> + '_ {
        self.units
            .iter()
            .enumerate()
            .filter(|(i, _)| self.common[i / 2].rate().is_ok())
            .flat_map(|(_, u)| (0..2).filter_map(|j| u.armed(j)))
            .chain(
                self.dfsdm_enabled
                    .then_some(&self.dfsdm)
                    .into_iter()
                    .flat_map(|d| d.triggers().map(|(_, sel)| filter_source(sel).1)),
            )
    }
    pub fn watches(&self, i: usize) -> bool {
        self.sources()
            .any(|s| s.timer().is_some_and(|(t, _)| t == i))
    }
    pub fn trigger_deadline(&self, timers: &[Tim]) -> Option<Tick> {
        self.sources()
            .filter_map(Source::timer)
            .filter_map(|(i, ch)| timers.get(i)?.trigger_deadline(ch))
            .min()
    }
    pub fn timer_edges(&mut self, i: usize, e: Edges, now: Tick) {
        self.edges(now, |_, s| s.edges(i, e))
    }
    /// HRTIM emits a complete trigger pulse on a matching event.
    pub fn hrtim_edges(&mut self, mask: u8, now: Tick) {
        self.edges(now, |_, s| match s {
            Source::Hrtim(i) if mask & (1 << i) != 0 => 3,
            _ => 0,
        });
    }
    pub(crate) fn lptim_mask(&self) -> u8 {
        self.sources().fold(0, |mask, s| match s {
            Source::Lptim(i) => mask | 1 << i,
            _ => mask,
        })
    }
    /// RM0433 tables 212 and 213 use the same LPTIM selectors.
    pub fn lptim_edge(&mut self, i: usize, edge: u32, now: Tick) {
        self.edges(now, |_, s| if s == Source::Lptim(i) { edge } else { 0 })
    }
    pub fn exti_edge(&mut self, line: u32, edge: u32, now: Tick) {
        self.edges(now, |j, s| {
            if s == Source::Exti11 && line == [11, 15][j] {
                edge
            } else {
                0
            }
        })
    }
    fn edges(&mut self, now: Tick, edges: impl Fn(usize, Source) -> u32) {
        self.sync(now);
        if self.dfsdm_enabled {
            self.dfsdm.edges(|_, sel| {
                let (j, s) = filter_source(sel);
                edges(j, s)
            });
        }
        let alternate = matches!(self.common[0].ccr & DUAL, 2 | 9);
        let target = usize::from(self.common[0].alternate_slave);
        for (i, u) in self.units.iter_mut().enumerate() {
            if self.common[i / 2].rate().is_err() {
                continue;
            }
            for j in [1, 0] {
                let paired = alternate && j == 1 && i < 2;
                if paired && i != target {
                    continue;
                }
                if let Some(s) = u.armed(j)
                    && edges(j, s) & u.polarity(j) != 0
                {
                    if paired {
                        self.common[0].alternate_slave = i == 0;
                    }
                    u.launch(j)
                }
            }
        }
    }
}

impl Adc {
    pub(crate) fn watches_pads(&self) -> bool {
        self.sources().any(|s| s == Source::Exti11)
    }
    pub(crate) fn watch_mask(&self) -> u16 {
        self.sources()
            .filter_map(Source::timer)
            .fold(0, |mask, (i, _)| mask | 1 << i)
    }
}
