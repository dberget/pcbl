# PCBL

PCBL is a small programming language for circuit boards. A source file describes
the parts, the wiring and the design rules. The compiler places and routes the
board, checks it and writes a KiCad file. If a check fails, it reports the error.

![PCBL code, the board that it compiles to, and the result of the checker](docs/code-and-board.png)

*A 555 blinker, shortened. The full [circuit](compiler/examples/blinker.contract.pcbl) and
[layout](compiler/examples/blinker.intent.pcbl) are two files.*

**Play in the browser:** [Simon](https://dberget.github.io/pcbl/docs/play/simon.html), a [piano](https://dberget.github.io/pcbl/docs/play/piano.html),
an [LED matrix](https://dberget.github.io/pcbl/docs/play/matrix.html) and a [weather station](https://dberget.github.io/pcbl/docs/play/weather.html).
Each is a simulated board that runs its real firmware.

It is designed for use by AI agents, and can be written by hand.

> **Note:** PCBL runs on x86-64 Linux. Its checker is included as a
> [built program](prebuilt/README.md), so you do not need Rattle to use it.

## Hello, LED

```pcbl
const supply = 5 V;
const drop = 2 V;             // a red LED
const limit = 330 Ohm;
assert((supply - drop) / limit < 10 mA, "too bright");

circuit Hello {
    size <= 20 x 12 mm;
    edge_clearance >= 0.3 mm;
    use J1: Header2;
    use R1: R0805 $(limit);
    use D1: Led0805 "red";

    net V5 at $(supply) { J1.1, R1.1 }
    net LED { R1.2, D1.A }
    net GND at 0 V { J1.2, D1.K }
}

layout Hello 8 x 8 mm {
    place J1 on edge.left;
    place R1 near J1.1 within 5 mm;
    place D1 near R1.2 within 5 mm;
    route all { width: 0.3 mm; }
}
```

The [full file](compiler/examples/hello.pcbl) also defines the parts and the
manufacturing limits. Volts, ohms and amps are types, so `330 Ohm + 2 V` is an
error. With a 100 Ohm resistor, the assertion fails:

```text
compile-time assertion: too bright
```

Other errors look like this:

```text
D1.K is never connected · unassigned pin. Add it to a net, or write unused D1.K: "reason";
A.U1.1 (VIN) accepts 3.6 to 6 V, but net V5 is 11 to 13 V · outside accepted voltage
route X (source:22) and route Y (source:23) are 0.199999 mm apart at (6, 3.2) mm on F.Cu · clearance is 0.2 mm
```

## Examples

![Six boards compiled from PCBL](docs/examples.png)

Source: [motor driver](conformance/cases/boards/agent-motor.pcbl),
[LiPo charger](conformance/cases/boards/agent-charger.pcbl),
[logger](conformance/cases/boards/agent-logger.pcbl),
[sensor breakout](conformance/cases/boards/agent-shifter.pcbl),
[two supplies](compiler/examples/supplies.contract.pcbl),
[filter bank](compiler/examples/filter-bank.pcbl).
The first four were designed by AI agents. Red is the front copper, blue is the back.

## Features

- **Programming:** functions, loops, generics and exact arithmetic with units. The
  [filter bank](compiler/examples/filter-bank.pcbl) has 1 to 16 channels, set by
  one constant.
- **Placement and routing:** `near`, `between`, `on edge.left`, `route all`, via
  limits and keepouts. Fixed coordinates and hand-drawn tracks also work.
- **Separate contract and layout:** the circuit and its rules can be in one file
  and the layout in another. The layout cannot change the circuit or the rules.
- **Pin choice:** a net can ask for any pin of a group, and the compiler takes the one
  that is easiest to route.
- **KiCad parts:** `pcbl part` writes a part from a KiCad symbol and footprint.
- **KiCad boards:** `pcbl import` writes a simple KiCad board as PCBL and checks that its
  copper [comes out the same](LANGUAGE.md#from-kicad-and-back). It says what it cannot take over.
- **Fixed layouts:** `pcbl freeze` writes down every place and track that the compiler chose.
- **Both sides:** parts can be on the back, such as a capacitor right behind its chip.
- **Electrical checks:** voltage ranges, logic levels, ratings, and current and heat
  in the [worst case](LANGUAGE.md#current-and-heat). Reversed LEDs and nets that go nowhere
  do not compile.
- **Custom rules:** for example, a capacitor within 3 mm of every supply pin.
- **Modules:** reusable circuits with their own wiring, rules and layout.
- **Products:** boards joined by cables and checked as one circuit, with a printed case
  or [bracket](LANGUAGE.md#bracket-motors-and-boards-on-one-print). It checks that the
  motors are strong enough for their arms, by rules of thumb not yet tested on a print.
- **Firmware:** a C header with the pins of each AVR chip, and a
  [simulator](sim/README.md) that runs the compiled firmware on the board. It knows
  one chip so far, the ATtiny1614.
- **Board test:** a program for the chip that finds solder bridges and tries each light,
  button and buzzer, written from the wiring.

![Three boards running their firmware in the simulator](docs/simulation.jpg)

*An LED matrix, the game Simon and a weather station, [simulated](sim/README.md#running-firmware-on-a-board).*

## Verification

Every board is checked by a separate program written in
[Rattle](https://github.com/anthropics/rattle), a language with machine-checked
proofs. The program is 200 KB and [included](prebuilt/README.md). These properties of an
accepted board are [proved](compiler/PROOFS.md):

- Copper of different nets is at least the clearance apart.
- Track widths, drills and annular rings are within limits.
- Every pin has one net, or a reason to be unused.
- Every net is connected.

The proofs start from a list of shapes in whole nanometres. Converting the source
to that list, the voltage checks and most custom rules are tested, not proved. The
[test suite](conformance/README.md) has 251 boards, including each limit at its
exact value and 1 nm past it, plus random tests. KiCad is used as a second check.

## Build

Requires x86-64 Linux and [Rust](https://rustup.rs).

```sh
git clone https://github.com/dberget/pcbl && cd pcbl
make native
compiler/target/release/pcbl build compiler/examples/hello.pcbl --out hello
```

`make native` takes about half a minute on a 12-core machine.

`hello/board.html` shows the board and the source line of each track.
`hello/board.kicad_pcb` opens in KiCad with the board's own limits set. KiCad can
export manufacturing files.

### Build the checker yourself

This checks the proofs again. It needs [Bazel](https://bazel.build), and Rattle next to
this repository,
[built from source](https://github.com/anthropics/rattle/blob/main/rattle/README.md#building-from-source).
That takes four to six hours on a 12-core machine with 32 GB of memory.

```sh
git clone https://github.com/anthropics/rattle ../rattle
(cd ../rattle/rattle && ./bootstrap.sh)
make checker
```

## Status

PCBL is an experiment. No PCBL board has been manufactured yet, so review a board
before ordering it. Signal speed, start-up and short circuits are not checked.
Board text and slotted pads are not supported. Parts from KiCad's libraries need their
voltages added by hand.

## Documentation

| | |
|---|---|
| [LANGUAGE.md](LANGUAGE.md) | The language |
| [compiler/PROGRAMMING.md](compiler/PROGRAMMING.md) | Functions, loops, units |
| [compiler/INTENT.md](compiler/INTENT.md) | Placing and routing by intent |
| [compiler/README.md](compiler/README.md) | How the compiler works |
| [compiler/PROOFS.md](compiler/PROOFS.md) | The proofs and their limits |
| [prebuilt/](prebuilt/README.md) | The checker, already built |
| [sim/](sim/README.md) | Running firmware on a board |
| [conformance/](conformance/README.md) | The tests |

Apache 2.0.
