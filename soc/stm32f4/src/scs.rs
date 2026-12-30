//! Cortex-M4 r0p1 system control registers (DDI 0403E B3.2, PM0214).
//! Most debug registers remain absent; the RTIC monotonic uses DEMCR and DWT CYCCNT.
pub use mimop_cortex_m::mainline::scs::ScsFlags;

/// Implemented Cortex-M4 system control registers.
pub type Scs = mimop_cortex_m::mainline::scs::Scs<crate::f411::Stm32f411>;

#[cfg(test)]
mod tests {
    use super::Scs;

    #[test]
    fn chip_registers() {
        let mut scs = Scs::new();
        assert_eq!(scs.read(0xe000_ed00), Ok(0x410f_c241));
        assert_eq!(scs.read(0xe000_e004), Ok(2));
        assert_eq!(scs.read(0xe000_e01c), Ok(12500));
        assert_eq!(scs.read(0xe000_ed14), Ok(0x200));
        scs.nvic.write_lane(0xe000_e400, 1, 0xff).unwrap();
        assert_eq!(scs.nvic.read_lane(0xe000_e400, 1), Ok(0xf0));
    }

    #[test]
    fn mpu_window() {
        let mut scs = Scs::new();
        for address in (0xe000_ed90..=0xe000_edb8).step_by(4) {
            scs.write(address, 0).unwrap();
            assert_eq!(
                scs.read(address),
                Ok(if address == 0xe000_ed90 { 0x800 } else { 0 })
            );
        }
    }
}
