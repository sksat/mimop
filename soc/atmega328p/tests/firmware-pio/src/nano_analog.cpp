// Prints A6 and A7, the analog-only inputs of the Arduino Nano.
#include <Arduino.h>

void setup() {
    Serial.begin(115200);
    pinMode(LED_BUILTIN, OUTPUT);
}

void loop() {
    Serial.print(analogRead(A6));
    Serial.print(' ');
    Serial.println(analogRead(A7));
    digitalWrite(LED_BUILTIN, !digitalRead(LED_BUILTIN));
}
