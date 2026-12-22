# SPDX-License-Identifier: Apache-2.0
# Builds a board, the firmware for it, and runs one on the other.
# Each example sets NAME and CLOCK. A product also sets SOURCES, itself first.
PCBL ?= ../../../compiler/target/release/pcbl
SIM ?= ../../target/release/pcbl-sim
CC = avr-gcc
# Of a product, HEADERS is the folder of the board with the chip.
HEADERS ?= build/board
SOURCE ?= main.c
FLAGS = -mmcu=attiny1614 -DF_CPU=$(CLOCK) -Os -Wall -Wextra -std=gnu11

run: build/$(NAME).elf
	$(SIM) build/board --firmware $< --script $(NAME).sim --page build/sim.html

ifndef SOURCES
build/board: $(NAME).contract.pcbl $(NAME).layout.pcbl
	mkdir -p build && rm -rf $@
	$(PCBL) build $(NAME).contract.pcbl --layout $(NAME).layout.pcbl --out $@
else
build/board: $(SOURCES)
	mkdir -p build && rm -rf $@
	$(PCBL) build $< --out $@
endif

build/$(NAME).elf: $(SOURCE) build/board
	$(CC) $(FLAGS) $(LDFLAGS) -I$(HEADERS) $< -o $@

# A page on which somebody can use the board. PLAY says where to put it.
WASM ?= ../../target/wasm32-unknown-unknown/release/pcbl_sim.wasm
PLAY ?= build/live.html
live: build/$(NAME).elf
	$(SIM) build/board --firmware $< --live $(PLAY) --wasm $(WASM)

# The test that pcbl writes for a soldered board. It keeps the clock of a new chip. CHIP is its name on the board.
CHIP ?= U1
build/selftest.elf: build/board
	$(CC) $(FLAGS) -UF_CPU $(LDFLAGS) $(HEADERS)/board.$(CHIP).test.c -o $@
selftest: build/selftest.elf

# Load firmware through the programming pin with a serial adapter, by avrdude.
# FIRMWARE=build/selftest.elf loads the test.
PORT ?= /dev/ttyUSB0
FIRMWARE ?= build/$(NAME).elf
flash: $(FIRMWARE)
	avrdude -c serialupdi -P $(PORT) -b 115200 -p t1614 -U flash:w:$<:e

clean:
	rm -rf build
.PHONY: run live selftest flash clean
