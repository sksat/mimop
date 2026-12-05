/* SPDX-License-Identifier: MPL-2.0 */
#ifndef ESSIUN_PICO_H
#define ESSIUN_PICO_H
#include <stdint.h>
#include <stdbool.h>
#include <stddef.h>
typedef unsigned int uint;
#define PICO_SDK_VERSION_MAJOR 2
#define __force_inline __attribute__((always_inline)) inline
#define count_of(a) (sizeof(a) / sizeof((a)[0]))
static inline uint get_core_num(void) { return *(volatile uint32_t *)0xd0000000u; }
static inline uint __get_current_exception(void) { uint x; __asm volatile("mrs %0, ipsr":"=r"(x)); return x; }
static inline void tight_loop_contents(void) { __asm volatile("nop"); }
static inline void panic_unsupported(void) { __asm volatile("udf #0"); for (;;) {} }
typedef uint64_t absolute_time_t;
static inline absolute_time_t get_absolute_time(void) {
    volatile uint32_t *t = (volatile uint32_t *)0x40054024u; /* TIMERAWH, TIMERAWL */
    uint32_t hi, lo, check;
    do { hi = t[0]; lo = t[1]; check = t[0]; } while (hi != check);
    return ((uint64_t)hi << 32) | lo;
}
static inline int64_t absolute_time_diff_us(absolute_time_t a, absolute_time_t b) { return (int64_t)(b - a); }
static inline bool time_reached(absolute_time_t t) { return (int64_t)(get_absolute_time() - t) >= 0; }
#endif
