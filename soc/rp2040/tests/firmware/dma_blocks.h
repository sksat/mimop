// RP2040 §2.5.6.2. Wrap the control channel's write pointer over
// the final registers of an alias. A null trigger ends each list.
#include <stdint.h>
#define REG(a) (*(volatile uint32_t *)(a))
#define DMA(i) ((volatile uint32_t *)(0x50000000 + 64 * (i)))
#define CTRL (1u | (63u << 15) | (1u << 21))
#define N 128
static uint32_t blocks[N + 1][WIDTH], src[256], dst[8192];
static volatile unsigned done;

void dma_irq(void) {
  REG(0x50000400) = 1u << DATA;
  done = 1;
}

void reset_handler(void) {
  REG(0x4000c000) = 0;
  while (!(REG(0x4000c008) & 4)) {
  }
#ifdef PIO_CLOCK
  // §3.5.2. Independent divided SM executing JMP 0.
  REG(0x50200048) = 0;
  REG(0x502000c8) = 16 << 16;
  REG(0x50200000) = 1;
#endif
  REG(0x50000404) = 1u << DATA;
  REG(0xe000e100) = 1u << 11;
  for (unsigned i = 0; i < 256; i++)
    src[i] = i * 37;
  const unsigned flags = CTRL | 0x30 | (CONTROL << 11);
  for (unsigned i = 0; i <= N; i++) {
    unsigned addr = (unsigned)&src[(i * 37) & 127];
#if WIDTH == 2
    blocks[i][0] = 128;
    blocks[i][1] = i == N ? 0 : addr; // AL3 READ_ADDR_TRIG
#else
    blocks[i][0] = flags | 8;
    blocks[i][1] = addr;
    blocks[i][2] = (unsigned)&dst[(i & 127) * 64];
    blocks[i][3] = i == N ? 0 : 1 + (i & 63); // AL1 TRANS_COUNT_TRIG
#endif
  }
  for (;;) {
    done = 0;
    DMA(DATA)[4] = flags;
    DMA(DATA)[1] = (unsigned)dst;
    DMA(CONTROL)[0] = (unsigned)blocks;
    DMA(CONTROL)[1] = (unsigned)&DMA(DATA)[WIDTH == 2 ? 14 : 4];
    DMA(CONTROL)[2] = WIDTH;
    unsigned ring = (1 << 10) | ((WIDTH == 2 ? 3 : 4) << 6);
    DMA(CONTROL)[3] = CTRL | 0x38 | (CONTROL << 11) | ring;
#ifdef COMPUTE
    unsigned x = 1;
    do {
      for (int i = 0; i < 128; i++) {
        x = x * 33 + 1;
        __asm volatile("" : "+r"(x));
      }
    } while (!done);
#else
    __asm volatile("wfi");
#endif
  }
}
