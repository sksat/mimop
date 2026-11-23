// Instruction-heavy Arduino sketch used as the AVR interpreter performance
// workload (DESIGN.md §12.1) and as a correctness check of the C code path.
//
// Each iteration runs a deterministic CPU-bound kernel (LCG fill, insertion
// sort, CRC-16/CCITT over the sorted bytes, recursive Fibonacci) and prints
// the 16-bit checksum in hex over Serial. Timer0 millis() stays enabled (set
// up by init()), so the run also exercises the periodic overflow interrupt
// a real sketch carries. The companion E2E test recomputes the checksum on
// the host and compares it with the first printed lines.
#include <Arduino.h>

static const uint8_t N = 64;
static uint16_t buf[N];

static uint16_t fib(uint8_t n) {
    return n < 2 ? n : (uint16_t)(fib(n - 1) + fib(n - 2));
}

static uint16_t kernel(uint16_t seed) {
    uint16_t x = seed;
    for (uint8_t i = 0; i < N; i++) {
        x = (uint16_t)(x * 25173u + 13849u);
        buf[i] = x;
    }
    for (uint8_t i = 1; i < N; i++) {
        uint16_t v = buf[i];
        int8_t j = (int8_t)i - 1;
        while (j >= 0 && buf[j] > v) {
            buf[j + 1] = buf[j];
            j--;
        }
        buf[j + 1] = v;
    }
    uint16_t crc = 0xFFFF;
    const uint8_t *p = (const uint8_t *)buf;
    for (uint16_t k = 0; k < sizeof(buf); k++) {
        crc ^= (uint16_t)p[k] << 8;
        for (uint8_t b = 0; b < 8; b++) {
            crc = (crc & 0x8000) ? (uint16_t)((crc << 1) ^ 0x1021) : (uint16_t)(crc << 1);
        }
    }
    return (uint16_t)(crc ^ fib(15));
}

static uint16_t seed = 1;

void setup() {
    Serial.begin(115200);
}

void loop() {
    uint16_t c = kernel(seed);
    seed++;
    Serial.println(c, HEX);
}
