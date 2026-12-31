#include <Arduino.h>
#include <avr/power.h>

void setup() {
    clock_prescale_set(clock_div_8);
    PORTB = CLKPR;
    clock_prescale_set(clock_div_1);
}

void loop() {}
