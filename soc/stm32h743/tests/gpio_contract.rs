mod common;
use common::*;
#[test]
fn reset_gate_and_alias() {
    let mut b = bus();
    let g = 0x58020000;
    w(&mut b, g, 0);
    assert_eq!(r(&mut b, g), 0);
    w(&mut b, R + 0x140, 0x7ff);
    for i in 0..11 {
        let a = g + i * 1024;
        assert_eq!(
            [0, 8, 12].map(|o| r(&mut b, a + o)),
            match i {
                0 => [0xabffffff, 0xc000000, 0x64000000],
                1 => [0xfffffebf, 192, 256],
                _ => [u32::MAX, 0, 0],
            }
        );
    }
    w(&mut b, g, 1);
    w(&mut b, g + 24, 1);
    assert_eq!(r(&mut b, g + 20), 1);
    w(&mut b, R + 0x88, 1);
    assert_eq!(r(&mut b, g), 0);
    w(&mut b, R + 0x88, 0);
    assert_eq!(r(&mut b, g), 0xabffffff);
}

#[test]
fn package_registers_and_bonded_inputs_survive_resets() {
    use essiun_stm32h743::{Config, Package, Part, gpio::PortId, system::Stm32h743System};
    const S: u32 = 0x5800_0400;
    for (package, pkg, pmcr) in [
        (Package::Lqfp144, 2, 0x0300_0000),
        (Package::Tfbga240, 8, 0),
    ] {
        let mut sys = Stm32h743System::with_config(Config {
            part: Part::H753,
            package,
            hse_hz: None,
            hse_bypass: false,
            lse_hz: None,
        });
        let check = |b: &mut Bus| {
            w(b, R + 0xf4, 2);
            assert_eq!(r(b, S + 0x124), pkg);
            assert_eq!(r(b, S + 4), pmcr);
            w(b, S + 4, 0x0f00_0000);
        };
        check(sys.bus_mut());
        let mut sys = program_on(sys, &[0xe7fe]);
        let b = sys.bus_mut();
        check(b);
        w(b, R + 0x9c, 2);
        w(b, R + 0x9c, 0);
        check(b);

        w(b, R + 0x140, 0x7ff);
        w(b, R + 0x88, 0x7ff);
        w(b, R + 0x88, 0);
        for (port, pin) in [(PortId::I, 14), (PortId::K, 7), (PortId::K, 8)] {
            w(b, port.base(), 0);
            b.gpio_mut(port).set_external(pin, Some(true));
            assert_eq!(
                r(b, port.base() + 16) & (1 << pin) != 0,
                package == Package::Tfbga240 && pin != 8
            );
        }
    }
}
