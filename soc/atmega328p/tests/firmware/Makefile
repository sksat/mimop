CC = clang
TARGET = --target=avr -mmcu=atmega328p
LDFLAGS = -nostdlib

SRCS = $(wildcard *.S)
ELFS = $(SRCS:.S=.elf)

all: $(ELFS)

%.elf: %.S
	$(CC) $(TARGET) $(LDFLAGS) -o $@ $<

clean:
	rm -f *.o *.elf

.PHONY: all clean
