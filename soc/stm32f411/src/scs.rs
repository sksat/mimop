//! Cortex-M4 r0p1 system control registers (DDI 0403E B3.2, PM0214).
//! MPU and most debug registers remain absent; the RTIC monotonic uses DEMCR and DWT CYCCNT.
pub use essiun_stm32_mainline::scs::ScsFlags;

/// Implemented Cortex-M4 system control registers.
pub type Scs = essiun_stm32_mainline::scs::Scs<crate::chip::Stm32f411>;

#[cfg(test)]
mod tests {
    use super::Scs;
    #[test]
    fn mpu_window() {
        let mut scs = Scs::new();
        for address in (0xe000_ed90..=0xe000_edb8).step_by(4) {
            let error = essiun_core::bus::BusError::Unmapped { address };
            assert_eq!(scs.write(address, u32::MAX), Err(error.clone()));
            assert_eq!(scs.read(address), Err(error));
        }
    }
}
