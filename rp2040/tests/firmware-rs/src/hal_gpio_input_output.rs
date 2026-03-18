#![no_std]
#![no_main]

use core::fmt::Write;
use embedded_hal::digital::{InputPin, OutputPin};
use hal::clocks::init_clocks_and_plls;
use hal::fugit::RateExtU32;
use hal::pac;
use hal::Clock;
use panic_halt as _;
use rp2040_hal as hal;

/// Multi-pin GPIO test: read inputs, control outputs, report via UART.
///
/// - GPIO2, GPIO3: inputs
/// - GPIO16: output, mirrors GPIO3 input
/// - GPIO25: output (LED), set high if GPIO2 is high
/// - UART0: reports input state as hex ("IN:xx\r\n")
#[hal::entry]
fn main() -> ! {
    let mut pac = unsafe { pac::Peripherals::steal() };

    let mut watchdog = hal::Watchdog::new(pac.WATCHDOG);

    let clocks = init_clocks_and_plls(
        12_000_000,
        pac.XOSC,
        pac.CLOCKS,
        pac.PLL_SYS,
        pac.PLL_USB,
        &mut pac.RESETS,
        &mut watchdog,
    )
    .ok()
    .unwrap();

    let sio = hal::Sio::new(pac.SIO);
    let pins = hal::gpio::Pins::new(
        pac.IO_BANK0,
        pac.PADS_BANK0,
        sio.gpio_bank0,
        &mut pac.RESETS,
    );

    // Configure inputs
    let mut gpio2 = pins.gpio2.into_pull_down_input();
    let mut gpio3 = pins.gpio3.into_pull_down_input();

    // Configure outputs
    let mut led = pins.gpio25.into_push_pull_output();
    let mut gpio16 = pins.gpio16.into_push_pull_output();

    // Read inputs and control outputs
    let g2_high = gpio2.is_high().unwrap_or(false);
    let g3_high = gpio3.is_high().unwrap_or(false);

    if g2_high {
        led.set_high().unwrap();
    } else {
        led.set_low().unwrap();
    }

    if g3_high {
        gpio16.set_high().unwrap();
    } else {
        gpio16.set_low().unwrap();
    }

    // Read raw GPIO_IN value (lower byte) and report via UART
    // We read from SIO GPIO_IN directly for the hex report
    let gpio_in_raw = unsafe { (*pac::SIO::ptr()).gpio_in().read().bits() };
    let low_byte = (gpio_in_raw & 0xFF) as u8;

    // Set up UART0 for reporting
    let uart_pins = (
        pins.gpio0.into_function::<hal::gpio::FunctionUart>(),
        pins.gpio1.into_function::<hal::gpio::FunctionUart>(),
    );

    let mut uart = hal::uart::UartPeripheral::new(pac.UART0, uart_pins, &mut pac.RESETS)
        .enable(
            hal::uart::UartConfig::new(
                115200.Hz(),
                hal::uart::DataBits::Eight,
                None,
                hal::uart::StopBits::One,
            ),
            clocks.peripheral_clock.freq(),
        )
        .unwrap();

    write!(uart, "IN:{:02X}\r\n", low_byte).unwrap();

    loop {
        cortex_m::asm::nop();
    }
}
