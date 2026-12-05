/* SPDX-License-Identifier: MPL-2.0 */
#ifndef ESSIUN_MULTICORE_H
#define ESSIUN_MULTICORE_H
#include "hardware/irq.h"
#include "hardware/sync.h"
typedef struct { volatile uint32_t cpuid; uint32_t pad[19]; volatile uint32_t fifo_st, fifo_wr, fifo_rd; } sio_hw_t;
#define sio_hw ((sio_hw_t *)0xd0000000u)
static inline void multicore_fifo_drain(void) { while (sio_hw->fifo_st & 1u) (void)sio_hw->fifo_rd; }
static inline void multicore_fifo_clear_irq(void) { sio_hw->fifo_st = 0xffu; }
void multicore_reset_core1(void);
void multicore_launch_core1(void (*entry)(void));
#endif
