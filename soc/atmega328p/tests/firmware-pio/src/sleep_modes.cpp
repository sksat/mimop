#include <Arduino.h>
#include <Wire.h>
#include <avr/power.h>
#include <avr/sleep.h>
#include <avr/wdt.h>

volatile uint8_t seen;
ISR(ADC_vect) { seen = ADC == 512 ? 1 : 0; }
ISR(WDT_vect) { seen = 2; }
ISR(TIMER2_COMPA_vect) { TIMSK2 = 0; seen = 3; }

void low() {
    detachInterrupt(0);
    seen = 4;
}

void receive(int count) {
    if (count == 1 && Wire.read() == 42) GPIOR0 = 5;
}

void nap(uint8_t mode, uint8_t expected) {
    cli();
    seen = 0;
    set_sleep_mode(mode);
    sleep_enable();
    if (mode == SLEEP_MODE_PWR_DOWN) {
        sleep_bod_disable();
    }
    sei();
    sleep_cpu();
    sleep_disable();
    if (seen != expected) {
        GPIOR0 = 0xff;
        for (;;) {}
    }
    GPIOR0 = expected;
}

void setup() {
    power_timer0_disable();
    ADMUX = _BV(REFS0);
    ADCSRA = _BV(ADEN) | _BV(ADIE) | _BV(ADIF) | 7;
    nap(SLEEP_MODE_ADC, 1);
    ADCSRA = 0;
    power_adc_disable();

    cli();
    wdt_enable(WDTO_15MS);
    WDTCSR |= _BV(WDIE);
    nap(SLEEP_MODE_STANDBY, 2);
    wdt_disable();

    cli();
    TCCR2A = _BV(WGM21);
    TCCR2B = _BV(CS22);
    TCNT2 = 0;
    OCR2A = 80;
    TIFR2 = _BV(OCF2A);
    TIMSK2 = _BV(OCIE2A);
    power_timer2_disable();
    uint8_t frozen = TCNT2;
    delayMicroseconds(50);
    if (TCNT2 != frozen) for (;;) {}
    power_timer2_enable();
    nap(SLEEP_MODE_PWR_SAVE, 3);

    pinMode(2, INPUT_PULLUP);
    attachInterrupt(digitalPinToInterrupt(2), low, LOW);
    nap(SLEEP_MODE_PWR_DOWN, 4);

    Wire.begin(0x31);
    Wire.onReceive(receive);
    set_sleep_mode(SLEEP_MODE_EXT_STANDBY);
    sleep_mode();
}

void loop() {}
