#ifndef ESSIUN_RVTEST_CONFIG_H
#define ESSIUN_RVTEST_CONFIG_H

/* Hazard3 86fc4e3: hazard3_decode.v:394 accepts PAUSE as FENCE and NTL as
 * ADD-to-x0 hints; hazard3_instr_decompress.v:236-238 accepts compressed NTL. */
#define I_SUPPORTED
#define M_SUPPORTED
#define ZMMUL_SUPPORTED
#define A_SUPPORTED
#define ZAAMO_SUPPORTED
#define ZALRSC_SUPPORTED
#define C_SUPPORTED
#define ZCA_SUPPORTED
#define ZCB_SUPPORTED
#define ZCMP_SUPPORTED
#define ZBA_SUPPORTED
#define ZBB_SUPPORTED
#define ZBS_SUPPORTED
#define ZBKB_SUPPORTED
#define ZICSR_SUPPORTED
#define ZIFENCEI_SUPPORTED
#define ZICNTR_SUPPORTED
#define ZIHINTPAUSE_SUPPORTED
#define ZIHINTNTL_SUPPORTED
#define U_SUPPORTED
#define SM1P12P0_SUPPORTED

#define UDB_MXLEN 32
#define UDB_PHYS_ADDR_WIDTH 32
#define UDB_NUM_PMP_ENTRIES 8
#define UDB_NUM_USABLE_PMP_ENTRIES 8
/* hazard3_pmp.v:106-107 uses 32-byte minimum NAPOT regions (G=3); TOR/NA4
 * writes become OFF. The RP2350's three hardwired entries are omitted
 * because the QEMU reference models only the eight dynamic entries. */
#define UDB_PMP_GRANULARITY 3
#define UDB_PMP_NAPOT_SUPPORTED
#define UDB_MTVEC_MODES_0
#define UDB_MTVEC_MODES_1
#define UDB_MTVEC_BASE_ALIGNMENT_DIRECT 4
#define UDB_MTVEC_BASE_ALIGNMENT_VECTORED 4
/* hazard3_csr.v:684 hardwires mtval to zero. Misaligned data accesses trap. */
#define UDB_MCOUNTINHIBIT_IMPLEMENTED
#define UDB_MCOUNTENABLE_EN_0
#define UDB_MCOUNTENABLE_EN_1
#define UDB_MCOUNTENABLE_EN_2
/* hazard3_csr.v:450-465 has mcounteren.TM, but no time/timeh CSR;
 * derived_config.h therefore enables trap-handler emulation from CLINT mtime. */
#define UDB_MTVAL_WIDTH 0
#define UDB_MEI_INTR_IMPL
#define UDB_MSI_INTR_IMPL
#define UDB_MTI_INTR_IMPL

#endif
