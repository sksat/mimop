//! Cortex-M3 r1p1 system control registers (DDI 0403E B3.2, PM0056).
//! MPU and most debug registers remain absent; the RTIC monotonic uses DEMCR and DWT CYCCNT.
pub use essiun_stm32_mainline::scs::ScsFlags;

/// Implemented Cortex-M3 system control registers.
pub type Scs = essiun_stm32_mainline::scs::Scs<crate::chip::Stm32f103>;

#[cfg(test)]
mod tests {
    use super::Scs;
    #[test]
    fn mpu_window() {
        let mut scs = Scs::new();
        for address in (0xe000_ed90..=0xe000_edb8).step_by(4) {
            assert_eq!(scs.write(address, u32::MAX), Ok(()));
            assert_eq!(scs.read(address), Ok(0));
        }
    }
}
