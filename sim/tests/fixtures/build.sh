#!/bin/sh
# SPDX-License-Identifier: Apache-2.0
# Makes the files that the tests use: the logger's board and firmware as HEX.
# Needs avr-gcc and a built compiler. LDFLAGS is passed on to avr-gcc.
set -e
cd "$(dirname "$0")"
work=$(mktemp -d)
logger=../../examples/logger
../../../compiler/target/release/pcbl build $logger/logger.contract.pcbl --layout $logger/logger.layout.pcbl --out "$work/board" >/dev/null
cp "$work/board/board.net.json" "$work/board/board.svg" logger/

hex() { # name, clock, source
    avr-gcc -mmcu=attiny1614 -DF_CPU="$2" -Os -std=gnu11 -w $LDFLAGS -I"$work/board" "$3" -o "$work/$1.elf"
    avr-objcopy -O ihex -R .eeprom -R .fuse "$work/$1.elf" "$1.hex"
}
# The firmware with one thing changed.
change() { # name, clock, what sed does
    sed "$3" $logger/main.c > "$work/$1.c"
    cmp -s "$work/$1.c" $logger/main.c && { echo "$1 changes nothing"; exit 1; }
    hex "$1" "$2" "$work/$1.c"
}
hex logger 3333333UL $logger/main.c
hex arith 3333333UL arith.c
cc -O1 -fwrapv -w arith.c -o "$work/arith" && "$work/arith" > arith.txt
change no-idle 3333333UL '/TWI_BUSSTATE_IDLE_gc/d'
change cut-off 3333333UL '/USART_TXCIF_bm)) {}/d; /_delay_ms(20)/d'
change tx-input 3333333UL '/TX_PORT.DIRSET/d'
change too-fast 20000000UL 's/^int main(void) {/&\n    _PROTECTED_WRITE(CLKCTRL.MCLKCTRLB, 0);/'
change locked-clock 3333333UL 's/^int main(void) {/&\n    CLKCTRL.MCLKCTRLB = 0;/'
change no-interrupts 3333333UL 's/^    sei();//'
change too-early 3333333UL 's/_delay_ms(13)/_delay_ms(5)/'
change adc 3333333UL 's/^int main(void) {/&\n    ADC0.CTRLA = 1;/'

# The other examples: board and firmware.
for name in matrix piano simon weather; do
    d=../../examples/$name
    ../../../compiler/target/release/pcbl build $d/$name.contract.pcbl --layout $d/$name.layout.pcbl --out "$work/$name" >/dev/null
    mkdir -p $name
    cp "$work/$name/board.net.json" "$work/$name/board.svg" $name/
    avr-gcc -mmcu=attiny1614 -DF_CPU=10000000UL -Os -std=gnu11 -Wall -Wextra $LDFLAGS -I"$work/$name" $d/main.c -o "$work/$name.elf"
    avr-objcopy -O ihex -R .eeprom -R .fuse "$work/$name.elf" $name/$name.hex
    avr-gcc -mmcu=attiny1614 -Os -std=gnu11 -Wall -Wextra $LDFLAGS "$work/$name"/board.*.test.c -o "$work/test.elf"
    avr-objcopy -O ihex -R .eeprom -R .fuse "$work/test.elf" $name/test.hex
done

# Two boards and a cable, with the firmware of weather.
mkdir -p station
../../../compiler/target/release/pcbl build ../../examples/station/station.product.pcbl --out "$work/station" >/dev/null
cp "$work/station/board.net.json" "$work/station/board.svg" station/
avr-gcc -mmcu=attiny1614 -DF_CPU=10000000UL -Os -std=gnu11 -Wall -Wextra $LDFLAGS -I"$work/station/BASE" ../../examples/weather/main.c -o "$work/station.elf"
avr-objcopy -O ihex -R .eeprom -R .fuse "$work/station.elf" station/station.hex
rm -r "$work"
