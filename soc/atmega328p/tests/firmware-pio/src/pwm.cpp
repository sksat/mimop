#include <Arduino.h>

void setup() {
    const int pins[] = {3, 5, 6, 9, 10, 11};
    for (int pin : pins) analogWrite(pin, 64);
}
void loop() {}
