//! ST7789V four-wire serial interface (§8.4.5).
use super::dcs;

#[derive(Debug, Clone)]
pub struct St7789;

impl dcs::Controller for St7789 {
    const PROFILE: dcs::Profile = dcs::Profile {
        name: "ST7789",
        component: "st7789",
        memory: [240, 320],
        glass: [240, 240],
        // Existing projects address the configured glass directly.
        direct_at_origin: true,
    };
}

pub type Display = dcs::Display<St7789>;
pub(crate) const PROFILE: dcs::Profile = <St7789 as dcs::Controller>::PROFILE;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::RestoreState;

    // ST7789V §§9.1.20–22, 9.1.28: MY reflects the row in GRAM before cropping.
    #[test]
    fn reflected_rows_survive_power_controls() {
        let mut d = Display::with_offset([1, 2, 3], 240, 135, [0, 53]);
        for (cmd, bytes) in [
            (0x3a, &[0x55][..]),
            (0x36, &[0x80]),
            (0x2a, &[0, 0, 0, 0]),
            (0x2b, &[1, 10, 1, 11]),
            (0x2c, &[0xf8, 0, 0, 0x1f]),
        ] {
            d.pads(12);
            d.write(cmd, 8);
            d.pads(14);
            for &b in bytes {
                d.write(b, 8);
            }
        }
        d.pads(12);
        for cmd in [0x11, 0x29, 0x21, 0x10] {
            d.write(cmd, 8);
        }
        assert!(!d.frame().display_on);
        d.write(0x11, 8);
        assert!(d.frame().display_on);
        assert_eq!(&d.frame().rgb888[..3], &[255, 0, 0]);
        assert_eq!(d.frame().frame_counter, 1);
    }
    // ST7789V §§9.1.20–22, 9.1.28: advance through hidden pixels before cropping.
    #[test]
    fn offset_window_after_axis_exchange() {
        let mut d = Display::with_offset([1, 2, 3], 1, 1, [0, 1]);
        d.pads(12);
        for (cmd, data) in [(0x3a, 0x55), (0x36, 0x20)] {
            d.write(cmd, 8);
            d.pads(14);
            d.write(data, 8);
            d.pads(12);
        }
        d.write(0x2a, 8);
        d.pads(14);
        d.write(0, 16);
        let mut d: Display = postcard::from_bytes(&postcard::to_allocvec(&d).unwrap()).unwrap();
        d.validate_restored().unwrap();
        d.write(1, 16);
        d.pads(12);
        d.write(0x2c, 8);
        d.pads(14);
        d.write(0xf800, 16);
        assert_eq!(d.frame().rgb888, [0, 0, 0]);
        d.write(0x07e0, 16);
        assert_eq!(d.frame().rgb888, [0, 255, 0]);
    }
    #[test]
    fn partial_pixel_survives_restore_and_only_changes_count() {
        let mut d = Display::new([1, 2, 3], 2, 2);
        d.pads(12);
        for c in [0x11, 0x29, 0x3a] {
            d.write(c, 8);
        }
        d.pads(14);
        d.write(0x55, 8);
        d.pads(12);
        d.write(0x2c, 8);
        d.pads(14);
        d.write(0xf8, 8);
        let bytes = postcard::to_allocvec(&d).unwrap();
        let mut d: Display = postcard::from_bytes(&bytes).unwrap();
        d.validate_restored().unwrap();
        d.write(0, 8);
        d.write(0x07e0, 16);
        d.write(0x001f, 16);
        d.write(0, 16);
        d.write(0xf800, 16);
        let f = d.frame();
        assert_eq!(f.rgb888, &[255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0]);
        assert_eq!(f.frame_counter, 3);
        assert!(f.display_on && f.backlight);
        d.pads(8);
        assert!(!d.frame().display_on);
        d.pads(12);
        d.write(0x11, 8);
        d.write(0x29, 8);
        assert!(d.frame().display_on);
        d.write(0x28, 8);
        assert!(!d.frame().display_on);
    }
    #[test]
    fn window_rotation_and_bgr() {
        let mut d = Display::new([1, 2, 3], 2, 2);
        for (cmd, data) in [
            (0x3a, &[0x55][..]),
            (0x36, &[0x68]),
            (0x2a, &[0, 1, 0, 1]),
            (0x2b, &[0, 0, 0, 0]),
            (0x2c, &[]),
        ] {
            d.pads(12);
            d.write(cmd, 8);
            d.pads(14);
            for &b in data {
                d.write(b, 8);
            }
        }
        d.write(0xf800, 16);
        assert_eq!(&d.frame().rgb888[9..], &[0, 0, 255]);
        assert_eq!(d.frame().frame_counter, 1);
    }
    // §8.6: releasing CSX after a whole byte pauses the command. Drivers that send the
    // command and its data as separate transactions depend on it.
    #[test]
    fn a_command_continues_after_chip_select_is_released() {
        use crate::components::spi_target::SpiComponent;
        let mut component = SpiComponent::St7789(Box::new(Display::new([1, 2, 3], 2, 2)));
        let mut transaction = |dc: bool, bytes: &[u8]| {
            if let SpiComponent::St7789(d) = &mut component {
                d.pads(if dc { 14 } else { 12 });
            }
            component.select(true);
            for &b in bytes {
                component.exchange(b.into(), 8);
            }
            component.select(false);
        };
        transaction(false, &[0x3a]);
        transaction(true, &[0x55]);
        transaction(false, &[0x2c]);
        transaction(true, &[0xf8]);
        transaction(true, &[0x00]);
        let SpiComponent::St7789(d) = &component else {
            unreachable!()
        };
        assert_eq!(&d.frame().rgb888[..3], &[255, 0, 0]);
    }
}
