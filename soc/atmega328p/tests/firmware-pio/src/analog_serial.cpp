// Canonical Arduino "read an analog input and print it as hex over Serial"
// sketch. Exercises the full Arduino core path: Timer0 millis() (driven by
// init()), USART0 (Serial.begin / Serial.println), and the ADC (analogRead).
//
// The companion essiun E2E test injects 2.5 V on A0 with a 5 V reference,
// so analogRead(A0) is expected to yield code 512 (= 0x200), and
// Serial.println(v, HEX) is expected to emit the ASCII string "200\r\n"
// per iteration.
#include <Arduino.h>

void setup() {
    Serial.begin(9600);
}

void loop() {
    int v = analogRead(A0);
    Serial.println(v, HEX);
    delay(10);
}
