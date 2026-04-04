#![no_std]
#![no_main]

use core::fmt::Write;
use hal::clocks::init_clocks_and_plls;
use hal::fugit::RateExtU32;
use hal::pac;
use hal::Clock;
use hal::Timer;
use panic_halt as _;
use rp2040_hal as hal;

/// Timer test: initialize HAL timer, read counter value, report via UART.
///
/// The timer counter is driven by virtual time in the emulator
/// (125 ticks = 1 µs at 125 MHz). Reports "T:<microseconds>\r\n".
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

    // Initialize timer
    let timer = Timer::new(pac.TIMER, &mut pac.RESETS, &clocks);

    // Read current counter value (microseconds)
    let count = timer.get_counter().ticks();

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

    write!(uart, "T:{}\r\n", count).unwrap();

    loop {
        cortex_m::asm::nop();
    }
}
