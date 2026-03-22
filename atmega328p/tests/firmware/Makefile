AS = avr-as
LD = avr-ld
MCU = atmega328p

SRCS = $(wildcard *.S)
ELFS = $(SRCS:.S=.elf)

all: $(ELFS)

%.o: %.S
	$(AS) -mmcu=$(MCU) -o $@ $<

%.elf: %.o
	$(LD) -o $@ $<

clean:
	rm -f *.o *.elf

.PHONY: all clean
