#include <Arduino.h>
#include <EEPROM.h>

constexpr int EEPROM_ADDR = 0;
constexpr int BUTTON_PIN = 2; // INT0

volatile uint8_t counter = 0;
volatile bool dirty = false;

void on_press() {
    counter++;
    dirty = true;
}

void setup() {
    Serial.begin(9600);
    counter = EEPROM.read(EEPROM_ADDR);
    if (counter < 0x10) Serial.print('0');
    Serial.println(counter, HEX);

    pinMode(BUTTON_PIN, INPUT_PULLUP);
    attachInterrupt(digitalPinToInterrupt(BUTTON_PIN), on_press, FALLING);
}

void loop() {
    if (dirty) {
        noInterrupts();
        uint8_t c = counter;
        dirty = false;
        interrupts();
        EEPROM.update(EEPROM_ADDR, c);
    }
}
