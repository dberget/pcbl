# SPDX-License-Identifier: Apache-2.0
# Builds a board, the firmware for it, and runs one on the other.
# Each example sets NAME and CLOCK.
PCBL ?= ../../../compiler/target/release/pcbl
SIM ?= ../../target/release/pcbl-sim
CC = avr-gcc
FLAGS = -mmcu=attiny1614 -DF_CPU=$(CLOCK) -Os -Wall -Wextra -std=gnu11

run: build/$(NAME).elf
	$(SIM) build/board --firmware $< --script $(NAME).sim --page build/sim.html

build/board: $(NAME).contract.pcbl $(NAME).layout.pcbl
	mkdir -p build && rm -rf $@
	$(PCBL) build $(NAME).contract.pcbl --layout $(NAME).layout.pcbl --out $@

build/$(NAME).elf: main.c build/board
	$(CC) $(FLAGS) $(LDFLAGS) -Ibuild/board $< -o $@

clean:
	rm -rf build
.PHONY: run clean
