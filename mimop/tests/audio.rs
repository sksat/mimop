use mimop::{
    components::audio::{AudioPort, AudioSample, AudioStandard::*},
    time::Tick,
};

// RM0433 §50.9, RM0383 §20.4, RM0390 §26.6, RM0444 §35.7.
// Bit indices are relative to the first data bit of a left-aligned slot.
#[test]
fn serial_audio_word_select_and_padding() {
    for slot in [16, 32] {
        for width in [16, 24, 32].into_iter().filter(|w| *w <= slot) {
            for standard in [Philips, Left, Right, PcmShort, PcmLong] {
                for right in [false, true] {
                    for bit in 0..slot {
                        let ws = match standard {
                            Philips => right ^ (bit == slot - 1),
                            Left | Right => !right,
                            PcmShort => bit == slot - 1,
                            PcmLong => bit == slot - 1 || bit < 12,
                        };
                        assert_eq!(standard.ws(right, bit, slot), ws);
                        let first = if standard == Right { slot - width } else { 0 };
                        assert_eq!(
                            standard.data_bit(-1, width, slot, bit),
                            (first..first + width).contains(&bit)
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn samples_wait_for_their_channel_and_virtual_tick() {
    let mut port = AudioPort::default();
    let sample = AudioSample {
        tick: Tick(22),
        channel: 1,
        value: -123,
    };
    port.enqueue(sample).unwrap();
    assert_eq!(port.input(Tick(21), 1), 0);
    assert_eq!(port.input(Tick(22), 0), 0);
    assert_eq!(port.input(Tick(22), 1), -123);
    assert_eq!(port.input(Tick(24), 1), 0);
    port.capture(sample);
    assert_eq!(port.take(), Some(sample));
    assert_eq!(port.take(), None);
}
