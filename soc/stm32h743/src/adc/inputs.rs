//! DS12110 pin descriptions and RM0433 §25.4.4 connectivity.
use super::*;
use crate::dac::Dac;
use Pad::*;
use mimop_stm32_common::ip::{
    merge,
    opamp::{OpAmp, open_loop},
};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pad {
    Pa0C,
    Pa1C,
    Pc2C,
    Pc3C,
    Pa0,
    Pa1,
    Pc2,
    Pc3,
    Pa2,
    Pa3,
    Pa4,
    Pa5,
    Pa6,
    Pa7,
    Pb0,
    Pb1,
    Pc0,
    Pc1,
    Pc4,
    Pc5,
    Pf3,
    Pf4,
    Pf5,
    Pf6,
    Pf7,
    Pf8,
    Pf9,
    Pf10,
    Pf11,
    Pf12,
    Pf13,
    Pf14,
    Ph2,
    Ph3,
    Ph4,
    Ph5,
}
const ADC1: [Pad; 20] = [
    Pa0C, Pa1C, Pf11, Pa6, Pc4, Pb1, Pf12, Pa7, Pc5, Pb0, Pc0, Pc1, Pc2, Pc3, Pa2, Pa3, Pa0, Pa1,
    Pa4, Pa5,
];
const ADC3: [Pad; 17] = [
    Pc2C, Pc3C, Pf9, Pf7, Pf5, Pf3, Pf10, Pf8, Pf6, Pf4, Pc0, Pc1, Pc2, Ph2, Ph3, Ph4, Ph5,
];
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Inputs {
    #[serde(with = "mimop::state::array")]
    pads: [Option<u32>; 36],
    closed: [bool; 4],
    pub(super) vref: mimop_stm32_common::ip::vrefbuf::Vrefbuf,
    internal: mimop_stm32_common::ip::adc::Internal,
    opamp: [OpAmp; 2],
    dac: Dac,
}
const VDDA_MV: u32 = 3300;
impl Default for Inputs {
    fn default() -> Self {
        Self {
            pads: [None; 36],
            closed: [true; 4],
            vref: Default::default(),
            internal: Default::default(),
            opamp: Default::default(),
            dac: Default::default(),
        }
    }
}
pub(super) fn scale(csr: u32) -> u32 {
    [2500, 2048, 1800, 1500, 0, 0, 0, 0][((csr >> 4) & 7) as usize]
}
impl Adc {
    pub(crate) fn reset_vref(&mut self, now: Tick) {
        self.sync(now);
        self.inputs.vref = Default::default();
    }
    pub(crate) fn read_vref(&mut self, off: u32, now: Tick) -> u32 {
        self.sync(now);
        self.inputs.vref.read(off)
    }
    pub(crate) fn write_vref(
        &mut self,
        off: u32,
        value: u32,
        lanes: u32,
        now: Tick,
    ) -> Result<(), &'static str> {
        self.sync(now);
        self.inputs
            .vref
            .write(off, value, lanes, now, self.hz, 0x70, scale)
    }

    pub(crate) fn dac(&self) -> &Dac {
        &self.inputs.dac
    }
    pub(crate) fn dac_mut(&mut self, now: Tick) -> &mut Dac {
        self.sync(now);
        &mut self.inputs.dac
    }
    pub(crate) fn read_opamp(&self, i: usize, offset: u32) -> u32 {
        let o = &self.inputs.opamp[i];
        match offset {
            0 if self.inputs.calout(i) => o.csr | opamp::CALOUT,
            0 => o.csr,
            4 | 8 => o.trim((offset / 4 - 1) as usize),
            _ => 0,
        }
    }
    pub(crate) fn write_opamp(
        &mut self,
        i: usize,
        offset: u32,
        v: u32,
        lanes: u32,
        now: Tick,
    ) -> Result<(), &'static str> {
        self.sync(now);
        let o = &mut self.inputs.opamp[i];
        match offset {
            0 => {
                let csr = merge(o.csr, v, lanes, opamp::MASK);
                if csr & opamp::VP_RESERVED != 0 {
                    return Err("unsupported: reserved OPAMP VP_SEL");
                }
                o.csr = csr;
            }
            4 | 8 => o.write_trim((offset / 4 - 1) as usize, v, lanes),
            _ => {}
        }
        Ok(())
    }
    pub(crate) fn reset_opamp(&mut self, now: Tick) {
        self.sync(now);
        self.inputs.opamp = Default::default();
    }
    pub(crate) fn amplifier(&self, i: usize, pos: u32, neg: [u32; 2]) -> Option<u32> {
        self.inputs.amplifier(i, pos, neg)
    }
    pub(crate) fn dac_pad(&self, i: usize) -> Option<u32> {
        self.inputs
            .dac
            .output(i, false, self.inputs.vref.millivolts())
            .map(|v| (v + 2048) / 4096)
    }
    pub(crate) fn comp_sources(&self) -> [u32; 3] {
        let v = self.inputs.vref.millivolts();
        [
            self.inputs.internal.reference.unwrap_or(VREF_MV),
            self.inputs.dac.output(0, true, v).unwrap_or(0) / 4096,
            self.inputs.dac.output(1, true, v).unwrap_or(0) / 4096,
        ]
    }
    pub(crate) fn internal_voltage(&self, ch: u8) -> Option<u32> {
        self.inputs.internal.get(ch)
    }
    pub(crate) fn set_internal(&mut self, ch: u8, mv: Option<u32>, now: Tick) {
        self.sync(now);
        self.inputs.internal.set(ch, mv);
    }
    pub fn set_pad(&mut self, pad: Pad, mv: Option<u32>, now: Tick) {
        self.sync(now);
        self.inputs.pads[pad as usize] = mv
    }
    /// True closes the corresponding analog switch.
    pub fn set_switches(&mut self, pa0: bool, pa1: bool, pc2: bool, pc3: bool, now: Tick) {
        self.sync(now);
        self.inputs.closed = [pa0, pa1, pc2, pc3];
    }
}
fn negative(i: usize, ch: usize) -> Option<usize> {
    match ch {
        1 => Some(0),
        2..=5 => Some(ch + 4),
        10 | 11 => Some(ch + 1),
        12 | 18 if i != 2 => Some(ch + 1),
        16 if i == 0 => Some(17),
        13..=15 if i == 2 => Some(ch + 1),
        _ => None,
    }
}
impl Unit {
    pub(super) fn check_input(&self, i: usize, ch: usize, ccr: u32) -> Result<bool, &'static str> {
        if ch >= 20 {
            return Err("ADC channel out of range");
        }
        if i == 2 && ch >= 17 && ccr & [VBATEN, TSEN, VREFEN][ch - 17] == 0 {
            return Err("ADC internal channel disabled");
        }
        let mut needed = 1 << ch;
        if self.r[DIFSEL] & needed != 0 {
            needed |= 1 << negative(i, ch).ok_or("ADC channel without negative pad")?;
        }
        // RM0433 §25.4.12 gates the pad switch. ADC3 internal sources
        // have no I/O switch and are connected by ADC_CCR alone.
        Ok(!(i == 2 && ch >= 17) && self.r[PCSEL] & needed != needed)
    }
    pub(super) fn sample(&self, i: usize, ch: usize, inputs: &Inputs) -> u32 {
        // Use 1/4096 mV to avoid rounding a DAC code before conversion.
        let reference = inputs.vref.millivolts().max(1);
        let voltage = |k: usize| {
            let p = match (i, k) {
                (2, 17..=19) => {
                    return [
                        inputs.internal.battery.unwrap_or(3300) / 4,
                        inputs.internal.temperature.unwrap_or(TEMP_MV),
                        inputs.internal.reference.unwrap_or(VREF_MV),
                    ][k - 17]
                        * 4096;
                }
                _ if self.r[PCSEL] & (1 << k) == 0 => return 0,
                (1, 16 | 17) => return inputs.dac.output(k - 16, true, reference).unwrap_or(0),
                (2, _) => ADC3[k],
                (1, 2) => Pf13,
                (1, 6) => Pf14,
                _ => ADC1[k],
            };
            if p == Pc4
                && let Some(v) = inputs.amplifier(
                    0,
                    inputs.pads[Pb0 as usize].unwrap_or(0),
                    [Pc5, Pa7].map(|p| inputs.pads[p as usize].unwrap_or(0)),
                )
            {
                return v.min(reference) * 4096;
            }
            if matches!(p, Pa4 | Pa5)
                && let Some(v) = inputs.dac.output(usize::from(p == Pa5), false, reference)
            {
                return v;
            }
            let p = p as usize;
            let joined = p < 8 && inputs.closed[p % 4];
            inputs.pads[p]
                .or_else(|| if joined { inputs.pads[p ^ 4] } else { None })
                .unwrap_or(0)
                .min(reference)
                * 4096
        };
        let pos = voltage(ch);
        let raw = if self.r[DIFSEL] & (1 << ch) != 0 {
            (reference * 4096 + pos - negative(i, ch).map_or(0, voltage)) * 8 / reference
        } else {
            pos * 16 / reference
        };
        raw.min(65535) >> (16 - self.scan.bits)
    }
}

pub(crate) const TEMP_MV: u32 = 620;
pub(crate) const VREF_MV: u32 = 1216;
pub(crate) const fn code(mv: u32) -> u32 {
    mv * 65536 / 3300
}
pub(crate) fn switches(pmcr: u32) -> [bool; 4] {
    [24, 25, 26, 27].map(|i| pmcr & (1 << i) == 0)
}
impl Adc {
    pub(crate) fn pad(&self, p: Pad) -> Option<u32> {
        self.inputs.pads[p as usize]
    }
    pub(crate) fn inherit_pads(&mut self, old: &Self) {
        self.inputs.internal = old.inputs.internal;
        self.inputs.pads = old.inputs.pads
    }
    pub(crate) fn valid_inputs(&self, pmcr: u32, hz: u32) -> bool {
        self.inputs.internal.valid()
            && self.inputs.dac.valid()
            && self.inputs.vref.valid(Tick(self.now), 0x70)
            && self.hz == hz
            && self.inputs.closed == switches(pmcr)
            && self.inputs.pads.iter().flatten().all(|&v| v <= 3300)
            && self.inputs.opamp.iter().all(|o| o.valid(opamp::MASK))
    }
}

mod opamp {
    pub const FORCE_VP: u32 = 1 << 1;
    pub const VP_RESERVED: u32 = 1 << 3;
    pub const HIGH_SPEED: u32 = 1 << 8;
    pub const CALON: u32 = 1 << 11;
    pub const CALSEL_NMOS: u32 = 1 << 13;
    pub const USERTRIM: u32 = 1 << 18;
    pub const CALOUT: u32 = 1 << 30;
    pub const MASK: u32 = 0x2007_f96f;
}
impl Inputs {
    /// RM0433 §29.3.5: CALOUT falls at the code that cancels the offset.
    fn calout(&self, i: usize) -> bool {
        let o = &self.opamp[i];
        let pmos = o.csr & opamp::CALSEL_NMOS == 0;
        let mode = usize::from(o.csr & opamp::HIGH_SPEED != 0);
        o.csr & 1 != 0
            && o.csr & opamp::CALON != 0
            && !o.trimmed(mode, o.csr & opamp::USERTRIM != 0, pmos)
    }
    fn amplifier(&self, i: usize, pos: u32, neg: [u32; 2]) -> Option<u32> {
        let c = self.opamp[i].csr;
        if c & 1 == 0 {
            return None;
        }
        if c & opamp::CALON != 0 {
            return Some(if self.calout(i) { VDDA_MV } else { 0 });
        }
        let pos = if c & opamp::FORCE_VP != 0 {
            VDDA_MV * [33, 100, 500, 900][(c >> 12 & 3) as usize] / 1000
        } else if c & 4 == 0 {
            pos
        } else {
            self.dac
                .output(i, true, self.vref.millivolts())
                .unwrap_or(0)
                / 4096
        };
        Some(match c >> 5 & 3 {
            n @ 0..=1 => open_loop(pos, neg[n as usize]),
            2 => mimop_stm32_common::ip::comp::amplify(
                pos,
                if c & 1 << 17 == 0 { 0 } else { neg[0] },
                2 << (c >> 14 & 3),
            ),
            _ => pos,
        })
    }
}
