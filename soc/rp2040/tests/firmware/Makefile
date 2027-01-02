AS = arm-none-eabi-as
CC = arm-none-eabi-gcc
LD = arm-none-eabi-ld
ASFLAGS = -mcpu=cortex-m0plus -mthumb
CFLAGS = -mcpu=cortex-m0plus -mthumb -nostdlib -ffreestanding -Os
LDSCRIPT = minimal.ld

# Assembly-only firmware (each .s file that is NOT a *_startup.s produces an ELF)
# errata_e2e.rs builds the errata firmware, with and without the workaround.
ASM_SRCS := $(filter-out %_startup.s errata_%.s, $(wildcard *.s))
ASM_ELFS := $(ASM_SRCS:.s=.elf)

# C firmware with startup assembly (each .c file has a matching *_startup.s)
# rom_boot2_uart.c is a pico-sdk boot2 application that rom_flash_e2e.rs builds
# with its own linker script; it has no *_startup.s pair here.
C_SRCS := $(filter-out rom_boot2_uart.c, $(wildcard *.c))
C_ELFS := $(C_SRCS:.c=.elf)

all: $(ASM_ELFS) $(C_ELFS)

# Assembly-only: .s → .o → .elf
%.o: %.s
	$(AS) $(ASFLAGS) $< -o $@

$(ASM_ELFS): %.elf: %.o $(LDSCRIPT)
	$(LD) -T $(LDSCRIPT) $< -o $@

# C firmware: *_startup.o + *.o → .elf
$(filter-out sdk_mc_launch.elf,$(C_ELFS)): %.elf: %_startup.o %.o $(LDSCRIPT)
	$(LD) -T $(LDSCRIPT) $*_startup.o $*.o -o $@

%.o: %.c
	$(CC) $(CFLAGS) -c $< -o $@

clean:
	rm -f *.o *.elf

.PHONY: all clean

# The SDK translation unit is pinned as a submodule; only reachable sections
# enter this freestanding test ELF.
SDK_ROOT := $(abspath ../../../../third_party/pico-sdk)
SHIM_ROOT := $(abspath ../../../rp-common/tests/firmware/pico-sdk-shim)
SDK_INCLUDES := $(SDK_ROOT)/src/rp2040/hardware_regs/include $(SDK_ROOT)/src/rp2040/hardware_structs/include $(SDK_ROOT)/src/rp2040/pico_platform/include $(SDK_ROOT)/src/common/hardware_claim/include $(SDK_ROOT)/src/common/pico_base_headers/include $(SDK_ROOT)/src/common/pico_sync/include $(SDK_ROOT)/src/common/pico_time/include $(SDK_ROOT)/src/rp2_common/hardware_base/include $(SDK_ROOT)/src/rp2_common/hardware_irq/include $(SDK_ROOT)/src/rp2_common/hardware_sync/include $(SDK_ROOT)/src/rp2_common/hardware_sync_spin_lock/include $(SDK_ROOT)/src/rp2_common/hardware_timer/include $(SDK_ROOT)/src/rp2_common/pico_multicore/include $(SDK_ROOT)/src/rp2_common/pico_platform_common/include $(SDK_ROOT)/src/rp2_common/pico_platform_compiler/include $(SDK_ROOT)/src/rp2_common/pico_platform_panic/include $(SDK_ROOT)/src/rp2_common/pico_platform_sections/include $(SDK_ROOT)/src/rp2_common/pico_runtime/include $(SDK_ROOT)/src/rp2_common/pico_runtime_init/include
SDK_FLAGS := -DPICO_ARM=1 -DPICO_RP2040=1 -DPICO_RP2350=0 -DPICO_ON_DEVICE=1 -DPICO_BUILD=1 -DLIB_PICO_MULTICORE=1 -ffunction-sections -fdata-sections -ffile-prefix-map=$(abspath ../../../..)=. -I$(SHIM_ROOT) $(addprefix -I,$(SDK_INCLUDES))

sdk_mc_launch_sdk.o: $(SDK_ROOT)/src/rp2_common/pico_multicore/multicore.c
	$(CC) $(CFLAGS) $(SDK_FLAGS) -c $< -o $@

sdk_mc_launch_env.o: ../../../rp-common/tests/firmware/sdk_mc_launch_environment.c
	$(CC) $(CFLAGS) $(SDK_FLAGS) -c $< -o $@

sdk_mc_launch.o: sdk_mc_launch.c ../../../rp-common/tests/firmware/sdk_mc_launch_program.c
	$(CC) $(CFLAGS) $(SDK_FLAGS) -c $< -o $@

sdk_mc_launch.elf: sdk_mc_launch_startup.o sdk_mc_launch.o sdk_mc_launch_env.o sdk_mc_launch_sdk.o $(LDSCRIPT)
	$(CC) $(CFLAGS) -Wl,--gc-sections -Wl,--undefined=sdk_mc_vectors -T $(LDSCRIPT) $(filter %.o,$^) -lgcc -o $@
