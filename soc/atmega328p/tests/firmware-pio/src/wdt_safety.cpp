// Arduino sketch — Watchdog Timer (WDT) safe-recovery pattern.
//
// On boot, determine whether this entry is a cold boot or a recovery from a
// WDT-triggered system reset, then emit a banner via Serial. Re-arm the WDT
// with the shortest timeout and never feed it, so the device resets and
// re-enters setup() repeatedly: BOOT, WDT REBOOT, WDT REBOOT, ...
//
// Implementation note (important on Arduino-without-bootloader targets):
// The Arduino core's startup code in .init3 already calls wdt_disable() and
// clears MCUSR, so by the time setup() runs the WDRF bit is gone. The
// canonical avr-libc recipe is to mirror MCUSR into a .noinit variable from
// our OWN .init3 hook that runs BEFORE the core's clearing code. The naked
// + .init3 section attributes splice get_mcusr() into the C runtime init
// chain. mcusr_mirror lives in .noinit so it survives the WDT reset.

#include <Arduino.h>
#include <avr/io.h>
#include <avr/wdt.h>

uint8_t mcusr_mirror __attribute__((section(".noinit")));

void get_mcusr(void) __attribute__((naked, used, section(".init3")));
void get_mcusr(void) {
    mcusr_mirror = MCUSR;
    MCUSR = 0;
    wdt_disable();
}

void setup() {
    Serial.begin(9600);
    if (mcusr_mirror & (1 << WDRF)) {
        Serial.println("WDT REBOOT");
    } else {
        Serial.println("BOOT");
    }

    // NOTE: deliberately no Serial.flush() here. Arduino's HardwareSerial::flush()
    // spins until the USART_UDRE interrupt has drained its SW ring buffer, which
    // would never return inside an emulator that doesn't model USART_UDRE
    // interrupts. The emulator transmits each byte essentially instantly between
    // step_one() calls, so every write goes through the "buffer empty, UDRE set"
    // fast path direct-to-UDR0 and is delivered before the next print.

    // Shortest timeout (system-reset mode). The avr-libc macro performs the
    // WDCE|WDE timed-sequence write on WDTCSR for us.
    wdt_enable(WDTO_15MS);
}

void loop() {
    // Intentionally do nothing: never call wdt_reset(), so the dog times out
    // and the CPU reboots into setup() again.
}
