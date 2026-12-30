use mimop_core::lenient_mmio::*;
#[derive(serde::Serialize, serde::Deserialize, Default, Debug, Clone)]
pub struct Fallback {
    pub policy: MmioPolicy,
    #[serde(with = "store")]
    pub store: LenientMmio,
    /// Address of the next instruction.
    pub pc: u32,
}

impl PartialEq for Fallback {
    fn eq(&self, o: &Self) -> bool {
        self.policy == o.policy
            && self.pc == o.pc
            && self.store.warnings() == o.store.warnings()
            && self.store.to_state().values == o.store.to_state().values
    }
}

impl Eq for Fallback {}
impl Fallback {
    /// Read or write a register or memory location in little-endian order.
    pub fn access(
        &mut self,
        a: u32,
        n: usize,
        w: Option<u32>,
        now: u64,
        reason: String,
    ) -> Result<u32, String> {
        let Some((name, base, word)) = block(a) else {
            return Err(reason);
        };
        if self.policy == MmioPolicy::Strict {
            return Err(format!("{name} +{:#x}: {reason}", a - base));
        }

        let shift = (a & 3) * 8;
        let direction = if let Some(v) = w {
            self.store.write(
                word,
                v << shift,
                (u32::MAX >> (32 - n * 8)) << shift,
                MmioWriteKind::Normal,
            );
            MmioAccessDirection::Write
        } else {
            MmioAccessDirection::Read
        };
        self.store
            .record_access(name, base, word, a, direction, n as u8, now, self.pc);
        Ok(self.store.read(word) >> shift)
    }
}
fn block(a: u32) -> Option<(&'static str, u32, u32)> {
    let base = a & !1023;
    let name = match base {
        0x40000000 => "TIM2",
        0x40000400 => "TIM3",
        0x40004400 => "USART2",
        0x40004800 => "USART3",
        0x40004c00 => "USART4",
        0x40005400 => "I2C1",
        0x40007000 => "PWR",
        0x40010000 => "AFIO",
        0x40010400 => "EXTI",
        0x40010800 => "GPIOA",
        0x40010c00 => "GPIOB",
        0x40011000 => "GPIOC",
        0x40012400 => "ADC1",
        0x40012c00 => "TIM1",
        0x40013000 => "SPI1",
        0x40013800 => "USART1",
        0x40020000 => "DMA1",
        0x40021000 => "RCC",
        0x40022000 => "FLASH",
        0x40023400 => "USBFS",
        0x40026000 => "OPA",
        0x40026400 => "AWU",
        0x40027000 => "USBPD",
        _ => return None,
    };
    Some((name, base, a & !3))
}
mod store {
    use super::*;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    pub fn serialize<S: Serializer>(v: &LenientMmio, s: S) -> Result<S::Ok, S::Error> {
        v.to_state().serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<LenientMmio, D::Error> {
        LenientMmio::from_state(LenientMmioState::deserialize(d)?, &[], block)
            .map_err(serde::de::Error::custom)
    }
}
