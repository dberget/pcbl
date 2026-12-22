# Running firmware on a board

`pcbl-sim` runs compiled firmware on a board that `pcbl build` wrote. It emulates the
chip instruction by instruction, connects its pins as the board does, works out the
voltage of every net and decodes what comes out of the serial port.

```sh
cd sim && cargo build --release
cd examples/logger && make          # needs avr-gcc and a built pcbl
```

```text
     0.000 ms  U2 starts at 3.30 V, 3.33 MHz
     0.720 ms  serial  logger
    18.709 ms  serial  T 23.50 C, RH 41.00 %
```

`build/sim.html` plays the run again, with the voltages on the board, the serial text
and the signals.

![An LED matrix, the game Simon and a weather station, running](../docs/simulation.jpg)

| Example | |
|---|---|
| [logger](examples/logger) | Measures once a second, prints and sleeps |
| [matrix](examples/matrix) | 64 LEDs in a loop, two shift registers on SPI, scrolling text |
| [simon](examples/simon) | The game: four buttons, four colours and a buzzer. The page plays its tones |
| [piano](examples/piano) | Eight keys and a buzzer. The compiler chose the pins |
| [station](examples/station) | The weather station as two boards and a cable, with the same firmware and a case to print |
| [weather](examples/weather) | Sensor and 128 x 64 screen on one I2C bus, with a graph and two buttons |

Each has the board, the firmware in C, and a script that uses it.

## Play

`make live` in an example writes a page with the simulator in it. Its buttons can be
pressed, its buzzer sounds, and sliders set what a sensor feels. The page is one file
and needs no server. It needs the simulator for browsers, once:

```sh
rustup target add wasm32-unknown-unknown
make wasm          # in the top folder
```

Four examples are online: [Simon](https://dberget.github.io/pcbl/docs/play/simon.html), the
[piano](https://dberget.github.io/pcbl/docs/play/piano.html), the [LED matrix](https://dberget.github.io/pcbl/docs/play/matrix.html)
and the [weather station](https://dberget.github.io/pcbl/docs/play/weather.html). Their pages are in
[docs/play](../docs/play).

## Test and program a real board

`pcbl build` writes a test program for each ATtiny1614, such as `board.U1.test.c`, from
the wiring of the board. It looks for pins that are stuck or joined by solder, then lets
each light shine and each buzzer sound, and asks for each button. If the board has a net
`TX` at PB2, it reports there at 115200 baud:

```text
test of Simon
FAULT KEY1 is joined to KEY3
light D1
press SW1
NOT OK
```

In the end all lights shine if all is well, and blink if not. It cannot know whether a
light really shone, and it tests what is connected to the chip directly, not parts
behind a shift register. In the simulator it names every solder bridge between two
tested pins of the examples.

```sh
make selftest
make flash FIRMWARE=build/selftest.elf PORT=/dev/ttyUSB0
make flash PORT=/dev/ttyUSB0          # the firmware of the example
```

`flash` needs [avrdude](https://github.com/avrdudes/avrdude) 7 or later, and a serial
adapter whose RX and TX go to the pin UPDI, TX through 1 kOhm. It has not been tried
with a real board yet.

## Order

`board.html` and `sim.html` have an order button.

- **Assembled, by [JLCPCB](https://jlcpcb.com):** saves the three files that they ask
  for and opens their quote page. The parts come from the `buy` lines in the source,
  which [simon](examples/simon) has. Check the preview there: chips can be turned.
- **Bare, by [OSH Park](https://oshpark.com):** sends the board and opens their page
  with a preview and the price.

Nothing is ordered before you pay there. If the board does not meet what a shop asks
for, the button lists what to change. Chips arrive empty in both cases.

## Pins come from the board

For each AVR chip, `pcbl build` writes a header with its pins by the name of their net:

```c
/* net LED_DRIVE: pin 13 */
#define LED_DRIVE_PORT PORTA
#define LED_DRIVE_bp 3
#define LED_DRIVE_bm (1 << 3)
#define LED_DRIVE_PINCTRL PORTA.PIN3CTRL
```

Firmware that uses these names follows the board when a net moves to another pin. The
file is called `board.U2.h` for the chip `U2`. `UNUSED_PINS(X)` lists the pins that the
board marks as `unused`. The value of the part has to begin with `AT` or `AVR`, and the
pin names have to end in the port, as in `PA3` or `RESET_N_PA0`.

The simulator does not use the header. It connects the chip by pin number, with the pin
table from the datasheet, and reports a pin name that is wrong in the board.

## Scripts

A script says what happens to the board and what to expect. The exit code is 0 if all of
it came true and nothing else was wrong, so it can run in CI.

```text
serial TX RX 115200
set U3.temperature 23.5
expect serial "T 23.50 C" within 100 ms
expect D1 on within 10 ms
supply VBUS 4.4 V
expect V3V3 3.2 to 3.4 V
```

Buttons are pressed with `press SW1 for 100 ms`, and their contacts bounce. `show DS1`
prints what is on a screen and `show leds` what the LEDs show. `expect leds "#.#/.#."`
checks it. `pcbl-sim --help` lists all lines.

## What it reports

- A missing or too weak pull-up on I2C, by its estimated rise time. A cable counts with 100 pF for each metre
- An LED the wrong way round, or on another pin than the firmware uses
- More than 20 mA out of a pin
- A clock that is too fast for the supply voltage
- A write to a protected register without unlocking it
- Sleep while the serial port is still sending, or with interrupts off
- Any use of hardware that is not simulated

## What is simulated

| | |
|---|---|
| Chip | ATtiny1614: processor, pins, clock, USART0, TWI0 and SPI0 as hosts, RTC and PIT, TCB as a timer, sleep |
| Sensor | SHTC3 |
| Screen | Modules with an SSD1306, 128 x 64 pixels, on I2C. The value begins with `SSD1306` |
| Logic | 74HC595 |
| For people | Buttons and buzzers without electronics. The value begins with `button` or `buzzer` |
| Others | Resistors, LEDs, diodes, inductors as wires, and regulators, from the voltages in their `part` |

Not simulated: ADC, TCA, the watchdog, writing to EEPROM, other chips, and
everything that takes time in the circuit, such as capacitors charging, noise and ringing.
A supply is ideal and has no current limit. An LED drops 2 to 3 V, depending on its colour.

The chip follows Microchip's datasheet DS40002204A and the cycle counts in the AVR
Instruction Set Manual. It has not been compared with a real ATtiny1614. The tests
compare its arithmetic with that of the computer they run on, and check that 20 broken
boards and programs are found. `tests/fixtures/build.sh` makes their files again.
