use super::*;
#[derive(Default, Serialize, Deserialize, PartialEq)]
enum Phase {
    #[default]
    Idle,
    Starting(bool),
    Ready,
    Convert,
    Wait,
    Calibrate,
}
#[derive(Serialize, Deserialize)]
pub(super) struct Saadc {
    pub signal: Signal,
    phase: Phase,
    enabled: u32,
    power: u32,
    channels: [[u32; 4]; 8],
    resolution: u32,
    oversample: u32,
    rate: u32,
    ptr: u32,
    count: u32,
    base: usize,
    max: u32,
    amount: u32,
    channel: usize,
    sum: i32,
    samples: u32,
    started: u64,
}
impl Default for Saadc {
    fn default() -> Self {
        Self {
            signal: Default::default(),
            phase: Phase::Idle,
            enabled: 0,
            power: 1,
            channels: [[0, 0, 0x20000, 0x7fff8000]; 8],
            resolution: 1,
            oversample: 0,
            rate: 0,
            ptr: 0,
            count: 0,
            base: 0,
            max: 0,
            amount: 0,
            channel: 0,
            sum: 0,
            samples: 0,
            started: 0,
        }
    }
}
impl Saadc {
    pub(crate) fn requests_hf(&self) -> bool {
        self.phase != Phase::Idle
    }
    /// Analog inputs that the channels select, bit 0 for AIN0.
    pub fn inputs(&self) -> u32 {
        if self.enabled == 0 {
            return 0;
        }
        self.channels
            .iter()
            .flat_map(|&[positive, negative, ..]| [positive, negative])
            .filter(|input| (1..=8).contains(input))
            .fold(0, |mask, input| mask | 1 << (input - 1))
    }
    pub fn uses(&self, pins: u32) -> bool {
        self.enabled != 0
            && self.channels.iter().any(|c| {
                c[0] != 0
                    && c[..2]
                        .iter()
                        .any(|&p| (1..=8).contains(&p) && pins & (1 << (p - 1)) != 0)
            })
    }
    pub fn valid(&self) -> bool {
        self.channel < 8
            && self.signal.valid(0x3fffff)
            && self.enabled <= 1
            && self.power <= 1
            && self.count <= 32767
            && (self.phase == Phase::Idle || self.enabled == 1)
            && (matches!(self.phase, Phase::Idle | Phase::Calibrate) || self.amount < self.max)
            && self.resolution <= 3
            && self.oversample <= 8
            && self.max <= 32767
            && self.amount <= self.max
            && self.base <= SIZE as usize - 2 * self.max as usize
            && self.samples <= 256
            && self.sum.unsigned_abs() <= 256 * 16384
            && self.channels.iter().all(|c| c[2] >> 16 & 7 <= 5)
            && self.signal.due.is_some() == !matches!(self.phase, Phase::Idle | Phase::Ready)
    }
    fn first(&self, start: usize) -> Option<usize> {
        (start..8).find(|&i| self.channels[i][0] != 0)
    }
    fn duration(config: u32) -> u64 {
        let tacq = [3, 5, 10, 15, 20, 40][(config >> 16 & 7) as usize];
        (tacq + 2) * 64
    }
    fn convert(&mut self, now: u64) {
        self.phase = Phase::Convert;
        self.signal.due = Some(now.saturating_add(Self::duration(self.channels[self.channel][2])));
    }
    fn sample(&mut self, now: u64) -> Option<()> {
        self.channel = self.first(0)?;
        self.started = now;
        self.convert(now);
        Some(())
    }
    pub fn access(&mut self, now: u64, o: u32, w: Option<u32>) -> Option<u32> {
        match o {
            0..=12 if w == Some(1) && self.enabled == 1 => {
                match o {
                    0 if self.phase == Phase::Idle => {
                        if self.count == 0 || self.ptr & 1 != 0 {
                            return None;
                        }
                        let n = self.channels.iter().filter(|c| c[0] != 0).count();
                        if n == 0 || n > 1 && self.rate & 4096 != 0 {
                            return None;
                        }
                        let timer = self.rate & 4096 != 0;
                        if timer {
                            let c = self.channels[self.first(0)?][2];
                            let samples = if c & (1 << 24) != 0 {
                                1 << self.oversample
                            } else {
                                1
                            };
                            if u64::from(self.rate & 2047) * 4 < Self::duration(c) * samples {
                                return None;
                            }
                        }
                        self.base = Bus::sram_offset(self.ptr, 2 * self.count)?;
                        self.max = self.count;
                        self.amount = 0;
                        self.samples = 0;
                        self.sum = 0;
                        self.phase = Phase::Starting(timer);
                        self.signal.due = Some(now.saturating_add(64));
                    }
                    4 => match self.phase {
                        Phase::Starting(_) => self.phase = Phase::Starting(true),
                        Phase::Ready => self.sample(now)?,
                        _ => return None,
                    },
                    8 => {
                        self.phase = Phase::Idle;
                        self.signal.due = None;
                        self.signal.raise(1 << 5);
                    }
                    12 if self.phase == Phase::Idle => {
                        self.phase = Phase::Calibrate;
                        self.signal.due = Some(now.saturating_add(640000));
                    }
                    _ => return None,
                }
                Some(0)
            }
            0x400 if w.is_none() => Some(u32::from(matches!(
                self.phase,
                Phase::Convert | Phase::Calibrate
            ))),
            0x500 if self.power == 1 => {
                if w == Some(0) {
                    self.phase = Phase::Idle;
                    self.signal.due = None;
                }
                register(&mut self.enabled, w, 1)
            }
            0x62c => register(&mut self.ptr, w, !0),
            0x630 => register(&mut self.count, w, 32767),
            0x634 if w.is_none() => Some(self.amount),
            0xffc => {
                if w == Some(0) {
                    *self = Self::default();
                }
                register(&mut self.power, w, 1)
            }
            _ if w.is_some() && self.phase != Phase::Idle => None,
            0x510..=0x58c => {
                let c = &mut self.channels[((o - 0x510) / 16) as usize];
                match o & 15 {
                    0 | 4 if w.is_none_or(|v| v <= 9 || v == 13) => {
                        register(&mut c[((o & 15) / 4) as usize], w, 13)
                    }
                    8 if w.is_none_or(|v| v & !0x1171733 == 0 && v >> 16 & 7 <= 5) => {
                        register(&mut c[2], w, !0)
                    }
                    12 => register(&mut c[3], w, !0),
                    _ => None,
                }
            }
            0x5f0 => register(&mut self.resolution, w, 3),
            0x5f4 => register(&mut self.oversample, w, 8),
            0x5f8 if w.is_none_or(|v| v <= 2047 || (4176..=6143).contains(&v)) => {
                register(&mut self.rate, w, 6143)
            }
            _ => None,
        }
    }
    pub fn advance(
        &mut self,
        now: u64,
        supply: (u16, Option<u16>),
        analog: &[Option<u32>; 8],
        ram: &mut Dma<'_>,
    ) -> Option<()> {
        self.signal.due = None;
        match self.phase {
            Phase::Starting(run) => {
                self.signal.raise(1);
                self.phase = Phase::Ready;
                if run {
                    self.sample(now)?
                }
            }
            Phase::Calibrate => {
                self.signal.raise(16);
                self.phase = Phase::Idle;
            }
            Phase::Wait => self.sample(now)?,
            Phase::Convert => {
                let [pos, neg, c, limit] = self.channels[self.channel];
                // An externally supplied voltage is an ideal source. Bias only floating pins.
                let vdd = u32::from(supply.0);
                let voltage = |p, bias: u32| match p {
                    1..=8 => analog[(p - 1) as usize]
                        .unwrap_or([0, 0, vdd, vdd / 2][(bias & 3) as usize])
                        as i32,
                    9 => vdd as i32,
                    13 => i32::from(supply.1.unwrap_or(supply.0)) / 5,
                    _ => 0,
                };
                let diff = c & (1 << 20) != 0;
                let input = voltage(pos, c) - if diff { voltage(neg, c >> 4) } else { 0 };
                let reference = if c & 4096 != 0 {
                    vdd.max(4) as i32 / 4
                } else {
                    600
                };
                let (mul, div) = [
                    (1, 6),
                    (1, 5),
                    (1, 4),
                    (1, 3),
                    (1, 2),
                    (1, 1),
                    (2, 1),
                    (4, 1),
                ][(c >> 8 & 7) as usize];
                let scale = 1 << (8 + 2 * self.resolution - u32::from(diff));
                self.sum += (input * mul * scale / (div * reference))
                    .clamp(if diff { -scale } else { 0 }, scale - 1);
                self.samples += 1;
                self.signal.raise(4);
                if self.samples == 1 << self.oversample {
                    let result = (self.sum >> self.oversample) as i16;
                    self.sum = 0;
                    self.samples = 0;
                    let i = self.base + 2 * self.amount as usize;
                    ram.get_mut(i..i + 2)?
                        .copy_from_slice(&result.to_le_bytes());
                    self.amount += 1;
                    self.signal.raise(8);
                    if result >= (limit >> 16) as i16 {
                        self.signal.raise(1 << (6 + 2 * self.channel))
                    }
                    if result <= limit as i16 {
                        self.signal.raise(1 << (7 + 2 * self.channel))
                    }
                    if self.amount == self.max {
                        self.signal.raise(2);
                        self.phase = Phase::Idle;
                        return Some(());
                    }
                } else if c & (1 << 24) != 0 {
                    self.convert(now);
                    return Some(());
                }
                if let Some(i) = self.first(self.channel + 1) {
                    self.channel = i;
                    self.convert(now);
                    return Some(());
                }
                if self.rate & 4096 != 0 {
                    let due = self.started.saturating_add(u64::from(self.rate & 2047) * 4);
                    if due < now {
                        return None;
                    }
                    if due == now {
                        self.sample(now)?
                    } else {
                        self.phase = Phase::Wait;
                        self.signal.due = Some(due);
                    }
                } else {
                    self.phase = Phase::Ready
                }
            }
            _ => return None,
        }
        Some(())
    }
}
