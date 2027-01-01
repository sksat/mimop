use super::*;
use mimop::{bus::BusAccessor, state::SaveState, time::Tick};

const MEM: u32 = 0x2000_0000;
const START: u64 = 400;
pub(super) fn write(s: &mut System, a: u32, v: u32) {
    s.bus_mut().write32(&(), a, v).unwrap();
}
fn read(s: &mut System, a: u32) -> u32 {
    s.bus_mut().read32(&(), a).unwrap()
}
fn at(s: &mut System, t: u64) {
    s.run_until(Tick(START + t));
    assert_eq!(s.halt_reason(), None);
    assert_eq!(s.current_tick(), Tick(START + t));
}
pub(super) fn setup(sel: u32, edge: u32, dma: bool) -> System {
    let mut s = machine();
    let b = s.bus_mut();
    b.load_flash(0, &0x2000_4000u32.to_le_bytes());
    b.load_flash(4, &0x0800_0101u32.to_le_bytes());
    b.load_flash(0x100, &0xe7feu16.to_le_bytes());
    s.reset().unwrap();
    for &(a, v) in POWER {
        write(&mut s, a, v);
    }
    s.run_until(Tick(350));
    for &(a, v) in ENABLE {
        write(&mut s, a, v);
    }
    at(&mut s, 0);
    s.bus_mut().set_analog_input(INPUT, Some(1650));
    if dma {
        for &(a, v) in DMA {
            write(&mut s, a, v);
        }
    }
    arm(&mut s, sel, edge, dma);
    s
}
fn timer(s: &mut System, t: u32, cc: usize) {
    write(s, t + 44, 127);
    if cc == 0 {
        write(s, t + 4, 32);
    } else {
        // PWM2 starts low. No CCER, MOE, GPIO route or interrupt.
        write(s, t + 48 + 4 * cc as u32, 64);
        write(
            s,
            t + 24 + 4 * ((cc - 1) / 2) as u32,
            0x70 << (((cc - 1) % 2) * 8),
        );
    }
    write(s, t, 1);
}
pub(super) fn check_sample(s: &mut System, end: u64) {
    at(s, end - 1);
    assert_eq!(read(s, ADC) & EOC, 0);
    at(s, end);
    assert_eq!(read(s, ADC) & EOC, EOC);
    assert_eq!(read(s, DR), 2048);
}
#[test]
fn periodic_update_and_busy_pulse() {
    let mut s = setup(UPDATE, 1, false);
    timer(&mut s, TIM3, 0);
    at(&mut s, 130);
    write(&mut s, TIM3 + 20, 1);
    check_sample(&mut s, 128 + LATENCY);
    check_sample(&mut s, 258 + LATENCY);
}
#[test]
fn circular_dma_and_restore_before_wrap() {
    let mut s = setup(UPDATE, 1, true);
    timer(&mut s, TIM3, 0);
    at(&mut s, 127);
    let mut fork = s.fork().unwrap();
    for n in 1..=3 {
        let end = n * 128 + LATENCY + DMA_DELAY;
        at(&mut s, end - 1);
        let addr = MEM + ((n - 1) % 2) as u32 * 2;
        assert_eq!(
            s.bus_mut().read16(&(), addr).unwrap(),
            if n == 3 { 2048 } else { 0 }
        );
        at(&mut s, end);
        assert_eq!(s.bus_mut().read16(&(), addr).unwrap(), 2048);
        assert_eq!(read(&mut s, ADC) & EOC, 0);
        assert_eq!(read(&mut s, COUNT), if n % 2 == 0 { 2 } else { 1 });
    }
    while fork.current_tick() < s.current_tick() {
        assert!(fork.step_one());
    }
    assert_eq!(fork.save_state().unwrap(), s.save_state().unwrap());
}
#[test]
fn internal_pwm_edges() {
    for &edge in EDGES {
        let mut s = setup(PWM, edge, false);
        timer(&mut s, CC_TIMER, CC);
        if edge & 1 != 0 {
            check_sample(&mut s, 64 + LATENCY);
        }
        if edge & 2 != 0 {
            check_sample(&mut s, 128 + LATENCY);
        }
        if edge & 1 != 0 {
            check_sample(&mut s, 192 + LATENCY);
        }
    }
}
#[test]
fn exti11_pad() {
    let mut s = setup(EXTI, 1, false);
    high(&mut s);
    check_sample(&mut s, LATENCY);
}

#[test]
fn update_at_completion_still_sees_busy_adc() {
    let mut s = setup(UPDATE, 1, false);
    write(&mut s, TIM3 + 44, LATENCY as u32 - 1);
    write(&mut s, TIM3 + 4, 32);
    write(&mut s, TIM3, 1);
    // TRGO at L starts conversion. At 2L the second trigger is
    // sampled before EOC, so the next accepted trigger is at 3L.
    check_sample(&mut s, 2 * LATENCY);
    check_sample(&mut s, 4 * LATENCY);
}

#[test]
fn software_update_pulse_and_enable_level() {
    for &edge in EDGES {
        let mut s = setup(UPDATE, edge, false);
        write(&mut s, TIM3 + 20, 1);
        check_sample(&mut s, LATENCY);
        write(&mut s, TIM3 + 4, 16);
        write(&mut s, TIM3, 1);
        if edge & 1 != 0 {
            check_sample(&mut s, 2 * LATENCY);
        }
        at(&mut s, 2 * LATENCY + 1);
        write(&mut s, TIM3, 0);
        if edge & 2 != 0 {
            check_sample(&mut s, 3 * LATENCY + 1);
        }
    }
}
