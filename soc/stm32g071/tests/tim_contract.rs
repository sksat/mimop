use essiun_core::{bus::BusAccessor, time::Tick};
use essiun_stm32g071::bus::Stm32g071Bus;
use essiun_stm32g071::tim::{Tim, TimId};
use roxmltree::Document;

const RCC: u32 = 0x4002_1000;
const TIM6: u32 = 0x4000_1000;

#[test]
fn instance_register_resets_and_supported_masks_follow_svd() {
    let doc = Document::parse(include_str!(
        "../../../third_party/cmsis-svd-stm32/stm32g0/STM32G071.svd"
    ))
    .unwrap();
    let mut bus = Stm32g071Bus::new(None);
    for (i, id) in TimId::ALL.into_iter().enumerate() {
        let name = [
            "TIM1", "TIM2", "TIM3", "TIM6", "TIM7", "TIM14", "TIM15", "TIM16", "TIM17",
        ][i];
        let mut peripheral = doc
            .descendants()
            .find(|p| {
                p.has_tag_name("peripheral")
                    && p.children()
                        .any(|c| c.has_tag_name("name") && c.text() == Some(name))
            })
            .unwrap();
        if let Some(parent) = peripheral.attribute("derivedFrom") {
            peripheral = doc
                .descendants()
                .find(|p| {
                    p.has_tag_name("peripheral")
                        && p.children()
                            .any(|c| c.has_tag_name("name") && c.text() == Some(parent))
                })
                .unwrap();
        }
        let timer = Tim::new(id);
        let (gate, bit) = id.gate();
        bus.write32(&(), RCC + gate, bus.rcc.read(gate) | (1 << bit))
            .unwrap();
        for register in peripheral
            .descendants()
            .filter(|r| r.has_tag_name("register"))
        {
            let off = u32::from_str_radix(
                register
                    .children()
                    .find(|c| c.has_tag_name("addressOffset"))
                    .unwrap()
                    .text()
                    .unwrap()
                    .trim_start_matches("0x"),
                16,
            )
            .unwrap();
            let reset = register
                .children()
                .find(|c| c.has_tag_name("resetValue"))
                .map(|c| {
                    u32::from_str_radix(c.text().unwrap().trim_start_matches("0x"), 16).unwrap()
                })
                .unwrap_or(0);
            assert_eq!(
                bus.read32(&(), id.base() + off).unwrap(),
                reset,
                "{name} reset offset {off:#x}"
            );
            let mut svd_mask = 0u32;
            for field in register.descendants().filter(|f| f.has_tag_name("field")) {
                let number = |tag| {
                    field
                        .children()
                        .find(|c| c.has_tag_name(tag))
                        .unwrap()
                        .text()
                        .unwrap()
                        .parse::<u32>()
                        .unwrap()
                };
                let width = number("bitWidth");
                svd_mask |= (((1u64 << width) - 1) << number("bitOffset")) as u32;
            }
            if off <= 0x50
                && !register
                    .children()
                    .find(|c| c.has_tag_name("name"))
                    .unwrap()
                    .text()
                    .unwrap()
                    .ends_with("_Input")
            {
                assert_eq!(
                    timer.writable_mask(off) & !svd_mask,
                    0,
                    "{name} mask offset {off:#x}"
                );
            }
        }
    }
}

#[test]
fn tim6_update_irq_uses_doubled_pclk() {
    let mut b = Stm32g071Bus::new(None);
    b.write32(&(), RCC + 0x3c, 1 << 4).unwrap();
    b.write32(&(), RCC + 8, 4 << 12).unwrap();
    b.write32(&(), TIM6 + 0x28, 1).unwrap();
    b.write32(&(), TIM6 + 0x2c, 3).unwrap();
    b.write32(&(), TIM6 + 0x14, 1).unwrap();
    b.write32(&(), TIM6 + 0x10, 0).unwrap();
    b.write32(&(), TIM6 + 0x0c, 1).unwrap();
    b.write32(&(), TIM6, 1).unwrap();
    assert_eq!(b.next_event(), Some(Tick(8)));
    b.set_tick(Tick(8));
    assert_ne!(b.read32(&(), TIM6 + 0x10).unwrap() & 1, 0);
    assert!(b.timer_irq_lines()[4]);
}

#[test]
fn basic_timer_has_no_capture_compare_registers() {
    let mut b = Stm32g071Bus::new(None);
    b.write32(&(), RCC + 0x3c, 1 << 4).unwrap();
    b.write32(&(), TIM6 + 0x34, 0xffff).unwrap();
    assert_eq!(b.read32(&(), TIM6 + 0x34).unwrap(), 0);
    b.write32(&(), TIM6 + 0x18, 1 << 16).unwrap();
    assert_eq!(b.read32(&(), TIM6 + 0x18).unwrap(), 0);
}

#[test]
fn unsupported_g0_timer_modes_halt() {
    let mut b = Stm32g071Bus::new(None);
    b.write32(&(), RCC + 0x3c, 1 << 1).unwrap();
    b.write32(&(), 0x4000_0400 + 0x68, 1).unwrap();
    assert!(b.halt_reason().unwrap().contains("TISEL"));
}

#[test]
fn unsupported_kernel_and_extended_modes_halt() {
    for (address, value, reason) in [
        (RCC + 0x54, 1 << 22, "kernel clock"),
        (0x4001_2c00 + 0x54, 1 << 2, "CCMR3"),
        (0x4001_2c00 + 0x18, 1 << 16, "OCxM[3]"),
        (0x4001_2c00, 1 << 11, "UIFREMAP"),
    ] {
        let mut b = Stm32g071Bus::new(None);
        b.write32(&(), RCC + 0x40, 1 << 11).unwrap();
        b.write32(&(), address, value).unwrap();
        assert!(b.halt_reason().unwrap().contains(reason), "{reason}");
        if address != RCC + 0x54 {
            assert_eq!(b.read32(&(), address).unwrap() & value, value);
        }
    }
}

#[test]
fn tim6_one_pulse_stops_after_update() {
    let mut b = Stm32g071Bus::new(None);
    b.write32(&(), RCC + 0x3c, 1 << 4).unwrap();
    b.write32(&(), TIM6 + 0x2c, 3).unwrap();
    b.write32(&(), TIM6 + 0x0c, 1).unwrap();
    b.write32(&(), TIM6, 1 | 1 << 3).unwrap();
    assert_eq!(b.next_event(), Some(Tick(4)));
    b.set_tick(Tick(4));
    assert_eq!(b.read32(&(), TIM6).unwrap() & 1, 0);
    assert_eq!(b.next_event(), None);
}

#[test]
fn tim3_pwm_drives_pa6_edges() {
    let mut b = Stm32g071Bus::new(None);
    b.write32(&(), RCC + 0x34, 1).unwrap();
    b.write32(&(), RCC + 0x3c, 1 << 1).unwrap();
    b.write32(&(), 0x5000_0020, 1 << 24).unwrap();
    b.write32(&(), 0x5000_0000, 2 << 12).unwrap();
    let tim = 0x4000_0400;
    b.write32(&(), tim + 0x2c, 3).unwrap();
    b.write32(&(), tim + 0x34, 2).unwrap();
    b.write32(&(), tim + 0x18, 6 << 4).unwrap();
    b.write32(&(), tim + 0x20, 1).unwrap();
    b.write32(&(), tim, 1).unwrap();
    let mut levels = Vec::new();
    for tick in 0..9 {
        b.set_tick(Tick(tick));
        levels.push(b.read32(&(), 0x5000_0010).unwrap() & (1 << 6) != 0);
    }
    assert_eq!(
        levels,
        [true, true, false, false, true, true, false, false, true]
    );
}

#[test]
fn tim3_capture_samples_pa6_pad() {
    use essiun_stm32g071::gpio::PortId;
    let mut b = Stm32g071Bus::new(None);
    b.write32(&(), RCC + 0x34, 1).unwrap();
    b.write32(&(), RCC + 0x3c, 1 << 1).unwrap();
    b.write32(&(), 0x5000_0020, 1 << 24).unwrap();
    b.write32(&(), 0x5000_0000, 2 << 12).unwrap();
    let tim = 0x4000_0400;
    b.write32(&(), tim + 0x18, 1).unwrap();
    b.write32(&(), tim + 0x20, 1).unwrap();
    b.write32(&(), tim + 0x2c, 20).unwrap();
    b.write32(&(), tim, 1).unwrap();
    b.set_external(PortId::A, 6, Some(false));
    b.set_tick(Tick(3));
    b.set_external(PortId::A, 6, Some(true));
    assert_ne!(b.read32(&(), tim + 0x10).unwrap() & 2, 0);
    assert_eq!(b.read32(&(), tim + 0x34).unwrap(), 3);
}
