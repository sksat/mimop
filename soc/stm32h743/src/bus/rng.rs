//! Polling subset for reproducible test data. No entropy or health checks.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct Rng {
    control: u32,
    data: u32,
}
impl Rng {
    pub(super) fn read(&mut self, offset: u32) -> u32 {
        let ready = self.control & 4 != 0;
        match offset {
            0 => self.control,
            4 => u32::from(ready),
            _ => {
                if ready {
                    self.data = self.data.wrapping_mul(1664525).wrapping_add(1013904223);
                }
                self.data
            }
        }
    }
    pub(super) fn write(
        &mut self,
        offset: u32,
        value: u32,
        lanes: u32,
    ) -> Result<(), &'static str> {
        if offset == 0 {
            if value & lanes & 8 != 0 {
                return Err("RNG interrupt");
            }
            self.control = mimop_stm32_common::ip::merge(self.control, value, lanes, 0x24);
        }
        Ok(())
    }
}
