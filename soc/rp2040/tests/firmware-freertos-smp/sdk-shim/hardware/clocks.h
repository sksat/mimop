/* SPDX-License-Identifier: MPL-2.0 */
#ifndef MIMOP_CLOCKS_H
#define MIMOP_CLOCKS_H
#include "pico.h"
#define clk_sys 0
static inline uint32_t clock_get_hz(uint clock) { (void)clock; return 125000000u; }
#endif
