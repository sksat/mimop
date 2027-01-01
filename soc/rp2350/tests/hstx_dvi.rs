//! The DVI example of pico-examples, decoded from GPIO12-19 back to pixels.

use mimop_rp2350::system::Rp2350System;
use mimop_testkit::firmware::build_rp2350_pio;

const CONTROL: [u16; 4] = [0x354, 0x0ab, 0x154, 0x2ab];

/// DVI 1.0 figure 3-6.
fn decode(symbol: u16) -> u8 {
    let q = if symbol & 0x200 != 0 { !symbol } else { symbol } as u8;
    let d = q ^ (q << 1);
    if symbol & 0x100 != 0 { d } else { d ^ 0xfe }
}

#[test]
fn pico_examples_dvi_output_carries_the_image() {
    let Some(elf) = build_rp2350_pio(env!("CARGO_MANIFEST_DIR"), "pico2", "dvi_out_hstx_encoder")
    else {
        return;
    };
    let image = std::fs::read_to_string(
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../third_party/pico-examples/hstx/dvi_out_hstx_encoder/images/mountains_640x480_rgb332.h"),
    )
    .unwrap();
    let image: Vec<u8> = image
        .split_once('{')
        .unwrap()
        .1
        .split(',')
        .filter_map(|n| u8::from_str_radix(n.trim().trim_start_matches("0x"), 16).ok())
        .collect();
    assert!(image.len() >= 640 * 480, "{}", image.len());

    let mut sys = Rp2350System::new();
    sys.load_elf(&elf).unwrap();
    while sys.periph.hstx.read_ctrl(0) & 1 == 0 {
        assert!(sys.step_one(), "{:?}", sys.halt_reason());
        assert!(sys.current_tick().0 < 5_000_000);
    }
    sys.periph.hstx.enable_trace(1 << 20);
    // 45 blank lines, then eight visible ones; 800 symbols of 5 cycles each.
    const LINES: usize = 8;
    let end = sys.current_tick().0 + 53 * 800 * 5 + 2_000;
    while sys.current_tick().0 < end {
        assert!(sys.step_one(), "{:?}", sys.halt_reason());
    }
    let samples: Vec<_> = sys
        .periph
        .hstx
        .take_trace()
        .into_iter()
        .filter(|s| s.shifted)
        .collect();
    // The board puts lane 0 on GP12, lane 1 on GP18 and lane 2 on GP16.
    let symbols: Vec<[u16; 3]> = samples
        .as_chunks::<5>()
        .0
        .iter()
        .map(|word| {
            for s in word {
                for pair in [0, 2, 4, 6] {
                    for level in [s.p, s.n] {
                        assert_ne!(level >> pair & 1, level >> (pair + 1) & 1);
                    }
                }
            }
            [0, 6, 4].map(|pin| {
                word.iter().enumerate().fold(0, |w, (i, s)| {
                    w | u16::from(s.p >> pin & 1) << (2 * i)
                        | u16::from(s.n >> pin & 1) << (2 * i + 1)
                })
            })
        })
        .collect();

    // A line starts with the falling edge of hsync on lane 0.
    let mut lines: Vec<Vec<[u8; 3]>> = vec![];
    let mut sync = false;
    for s in &symbols {
        if CONTROL.contains(&s[2]) {
            let hsync = CONTROL.iter().position(|c| *c == s[0]).unwrap() & 1 == 0;
            if hsync && !sync {
                lines.push(vec![]);
            }
            sync = hsync;
        } else if let Some(line) = lines.last_mut() {
            line.push(s.map(decode));
        }
    }
    let visible: Vec<_> = lines.iter().filter(|l| l.len() == 640).collect();
    assert!(visible.len() >= LINES, "{} lines", visible.len());
    for (y, line) in visible.iter().take(LINES).enumerate() {
        for (x, got) in line.iter().enumerate() {
            let p = image[y * 640 + x];
            let want = [p << 6, p << 3 & 0xe0, p & 0xe0];
            assert_eq!(*got, want, "pixel {x},{y}");
        }
    }
}
