# SPDX-License-Identifier: Apache-2.0
# Builds the board, the firmware for it, and runs one on the other.
PCBL ?= ../../../compiler/target/release/pcbl
SIM ?= ../../target/release/pcbl-sim
CC = avr-gcc
FLAGS = -mmcu=attiny1614 -DF_CPU=3333333UL -Os -Wall -Wextra -std=gnu11

run: build/logger.elf
	$(SIM) build/board --firmware $< --script logger.sim --page build/sim.html

build/board: logger.contract.pcbl logger.layout.pcbl
	mkdir -p build && rm -rf $@
	$(PCBL) build logger.contract.pcbl --layout logger.layout.pcbl --out $@

build/logger.elf: main.c build/board
	$(CC) $(FLAGS) $(LDFLAGS) -Ibuild/board $< -o $@

clean:
	rm -rf build
.PHONY: run clean
