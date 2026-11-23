// USART transmit workload (DESIGN.md §12.1): Serial.print in a tight loop at
// 115200 baud, so the TX buffer stays full and the UDRE interrupt drives it.
#include <Arduino.h>

static uint32_t n;

void setup() { Serial.begin(115200); }

void loop() {
    Serial.print(F("count "));
    Serial.println(n++);
}
