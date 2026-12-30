//! Cortex-M3 r1p1 system control registers (DDI 0403E B3.2, PM0056).
//! MPU and most debug registers remain absent; the RTIC monotonic uses DEMCR and DWT CYCCNT.
pub use mimop_cortex_m::mainline::scs::ScsFlags;

/// Implemented Cortex-M3 system control registers.
pub type Scs = mimop_cortex_m::mainline::scs::Scs<crate::chip::Stm32f103>;

#[cfg(test)]
mod tests {
    use super::Scs;

    #[test]
    fn chip_registers() {
        let mut scs = Scs::new();
        assert_eq!(scs.read(0xe000_ed00), Ok(0x411f_c231));
        assert_eq!(scs.read(0xe000_e004), Ok(1));
        assert_eq!(scs.read(0xe000_e01c), Ok(0x2328));
        assert_eq!(scs.read(0xe000_ed14), Ok(0));
        scs.nvic.write_lane(0xe000_e400, 1, 0xff).unwrap();
        assert_eq!(scs.nvic.read_lane(0xe000_e400, 1), Ok(0xf0));
    }

    #[test]
    fn mpu_window() {
        let mut scs = Scs::new();
        for address in (0xe000_ed90..=0xe000_edb8).step_by(4) {
            assert_eq!(scs.write(address, u32::MAX), Ok(()));
            assert_eq!(scs.read(address), Ok(0));
        }
    }
}
