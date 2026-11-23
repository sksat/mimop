// Timer1 CTC interrupt workload (DESIGN.md §12.1). Timer1 runs at the full
// 16 MHz clock (CS10) in CTC mode with OCR1A = 15999, so COMPA fires at
// 1 kHz while loop() spins on a busy counter. This is the case where the
// run_until window budget depends on an exact CTC compare distance.
#include <Arduino.h>

static volatile uint16_t ticks;
static volatile uint32_t spins;

ISR(TIMER1_COMPA_vect) { ticks++; }

void setup() {
    Serial.begin(115200);
    cli();
    TCCR1A = 0;
    TCCR1B = (1 << WGM12) | (1 << CS10);
    OCR1A = 15999;
    TCNT1 = 0;
    TIMSK1 = (1 << OCIE1A);
    sei();
}

void loop() {
    spins++;
    if (ticks >= 100) {
        cli();
        ticks = 0;
        sei();
        Serial.println(spins);
    }
}
