// Arduino Wire (I2C) sensor read sketch.
//
// Drives an I2C transaction against a slave at 0x68: writes a one-byte
// register pointer (0x00), then reads two bytes back and emits them as
// uppercase ASCII hex followed by CRLF on USART0 TX. Mirrors the
// canonical Wire.beginTransmission / Wire.requestFrom idiom.
//
// Used by firmware_e2e::arduino_wire_sensor_reads_and_prints.
#include <Arduino.h>
#include <Wire.h>

constexpr uint8_t SLAVE_ADDR = 0x68;

void setup() {
    Serial.begin(9600);
    Wire.begin();    // master mode
    delay(5);
}

void loop() {
    // Select register 0x00 on the slave.
    Wire.beginTransmission(SLAVE_ADDR);
    Wire.write((uint8_t)0x00);
    Wire.endTransmission();

    // Read 2 bytes from the slave.
    Wire.requestFrom(SLAVE_ADDR, (uint8_t)2);
    uint8_t b0 = Wire.read();
    uint8_t b1 = Wire.read();

    // Serial.print(uint8_t, HEX) does not zero-pad, so do it manually.
    if (b0 < 0x10) Serial.print('0');
    Serial.print(b0, HEX);
    if (b1 < 0x10) Serial.print('0');
    Serial.print(b1, HEX);
    Serial.println();   // CRLF

    delay(100);
}
