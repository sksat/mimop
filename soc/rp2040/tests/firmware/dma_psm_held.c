// RP2040 §§2.5.6.2, 2.13. The DMA runs a list of control blocks forever while
// the PSM holds both processors in reset.
#include <stdint.h>
#define REG(a) (*(volatile uint32_t *)(a))
#define DMA(i) ((volatile uint32_t *)(0x50000000 + 64 * (i)))
#define PSM_FRCE_OFF REG(0x40010004)
#define CTRL (1u | (2u << 2) | (63u << 15) | (1u << 21))
#define CONTROL 10
#define DATA 2
#define N 64
static uint32_t blocks[N][4], src[256], dst[2048];
static uint32_t start;

void reset_handler(void) {
  REG(0x4000c000) = 0;
  while (!(REG(0x4000c008) & 4)) {
  }
  for (unsigned i = 0; i < 256; i++)
    src[i] = i * 37;
  const unsigned copy = CTRL | 0x30 | (CONTROL << 11);
  for (unsigned i = 0; i < N - 1; i++) {
    blocks[i][0] = copy;
    blocks[i][1] = (unsigned)&src[(i * 37) & 127];
    blocks[i][2] = (unsigned)&dst[i * 32];
    blocks[i][3] = 1 + (i & 31); // AL1 TRANS_COUNT_TRIG
  }
  // The last block points the control channel at the first one again.
  start = (unsigned)blocks;
  blocks[N - 1][0] = copy;
  blocks[N - 1][1] = (unsigned)&start;
  blocks[N - 1][2] = (unsigned)&DMA(CONTROL)[0];
  blocks[N - 1][3] = 1;
  DMA(CONTROL)[0] = (unsigned)blocks;
  DMA(CONTROL)[1] = (unsigned)&DMA(DATA)[4];
  DMA(CONTROL)[2] = 4;
  // Increment both sides and wrap the writes over the 16 bytes of the alias.
  DMA(CONTROL)[3] = CTRL | 0x30 | (CONTROL << 11) | (1 << 10) | (4 << 6);
  PSM_FRCE_OFF = 3 << 15;
  for (;;) {
  }
}
