use super::*;
pub(super) const FACTORY: [u32; 17] = [
    0xfffff320, 0xfffff343, 0xfffff35d, 0xfffff400, 0xfffff452, 0xfffff37b, 0xffff3fcc, 0xffff3f98,
    0xffff3f98, 0xffff0012, 0xffff004d, 0xffff3e10, 0xffffffe2, 0xffffff00, 0xffffff14, 0xffffff19,
    0xffffff50,
];
#[derive(Default, Serialize, Deserialize)]
pub(super) struct Temp {
    pub signal: Signal,
    value: u32,
    coeff: [u32; 17],
}
impl Temp {
    pub fn valid(&self) -> bool {
        self.signal.valid(1)
            && (-160..=340).contains(&(self.value as i32))
            && self
                .coeff
                .iter()
                .zip(FACTORY)
                .all(|(&v, f)| v == 0 || v == f)
    }
    pub fn advance(&mut self, temperature: i32) {
        self.signal.due = None;
        self.value = temperature as u32;
        self.signal.raise(1);
    }
    pub fn access(&mut self, now: u64, o: u32, w: Option<u32>) -> Option<u32> {
        match o {
            0 if w == Some(1) => {
                self.signal.due = Some(now.saturating_add(64 * 36));
                Some(0)
            }
            4 if w == Some(1) => {
                self.signal.due = None;
                Some(0)
            }
            0x508 if w.is_none() => Some(self.value),
            _ => {
                let i = match o {
                    0x520..=0x534 => (o - 0x520) / 4,
                    0x540..=0x554 => 6 + (o - 0x540) / 4,
                    0x560..=0x570 => 12 + (o - 0x560) / 4,
                    _ => return None,
                };
                if w.is_some_and(|v| v != 0 && v != FACTORY[i as usize]) {
                    return None;
                }
                register(&mut self.coeff[i as usize], w, !0)
            }
        }
    }
}

impl Bus {
    pub fn set_temperature(&mut self, celsius: f64) -> Result<(), mimop::board_io::InputError> {
        if !(-40.0..=85.0).contains(&celsius) {
            return Err(mimop::board_io::InputError::InvalidArgument(format!(
                "TEMP {celsius} outside -40..=85 °C"
            )));
        }
        self.temperature = (celsius * 4.).round() as i32;
        Ok(())
    }
}
