# PCBL

**A small programming language for circuit boards.** You write what the board is
and what it has to obey. The compiler places the parts, draws the copper and
hands you a KiCad file, or tells you exactly what is wrong.

![A layout in PCBL and the board that it compiles to](docs/blinker.png)

*The whole layout of a blinking light. Its [circuit](compiler/examples/blinker.contract.pcbl) is in a file of its own.*

It is made for AI agents, which are good at writing text and trying again, and
bad at dragging things around in a drawing program. It works for people too.

| | |
|---|---|
| **1 nanometre** | The smallest mistake it catches. A strand of DNA is 2.5 wide. |
| **1 in 100,000** | One track 1 nm too close, hidden among 100,000 tracks. Found in 1.9 seconds. |
| **6 milliseconds** | From source to a placed, routed and checked [hello board](compiler/examples/hello.pcbl). |
| **8 milliseconds** | A [program](compiler/examples/filter-bank.pcbl) that writes a 65-part board. |
| **322 random boards** | Placed and routed by itself in a minute. KiCad found nothing wrong with any of them. It gave up on 159 others. |
| **43,000 broken files** | Thrown at it in the same minute. No crash. |
| **0 rounding errors** | `0.1 + 0.2 == 0.3`, volts and ohms included. |

*Measured on a laptop processor from 2019. 1 nm is about the design. No factory is
that exact, so your board will not be either.*

> **Before you build it:** the checker is written in
> [Rattle](https://github.com/anthropics/rattle), which has to be built first.
> That takes four to six hours on a 12-core x86-64 Linux machine with 32 GB of
> memory. After that, PCBL itself builds in about a minute.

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

The [whole file](compiler/examples/hello.pcbl) also describes the parts and the
factory's limits. Volts, ohms and amps are types, so `330 Ohm + 2 V` does not
compile, and neither does a resistor that lets the LED burn:

```text
compile-time assertion: too bright
```

Forget a pin, overload a chip or put two tracks too close, and it says so:

```text
D1.K is never connected · unassigned pin. Add it to a net, or write unused D1.K: "reason";
A.U1.1 (VIN) accepts 3.6 to 6 V, but net V5 is 11 to 13 V · outside accepted voltage
route X (source:22) and route Y (source:23) are 0.199999 mm apart at (6, 3.2) mm on F.Cu · clearance is 0.2 mm
```

## What it can do

- **Program boards.** Functions, loops, generics and exact arithmetic with units.
  [One example](compiler/examples/filter-bank.pcbl) grows from 1 to 16 channels
  by changing a number.
- **Place and route by intent.** `near`, `between`, `on edge.left`, `route all`,
  via budgets and areas to avoid. Or give coordinates and draw the copper
  yourself.
- **Lock the requirements.** Keep the circuit and its rules in one file and the
  layout in another. Whoever draws the board cannot loosen what it has to meet.
- **Check electricity, not only copper.** Voltage ranges, logic levels and
  ratings, and rules of your own such as "a capacitor within 3 mm of every
  supply pin".
- **Reuse circuits.** A block brings its wiring, its rules and its copper.

## Why trust it

The last word belongs to a small checker written in
[Rattle](https://github.com/anthropics/rattle), a language in which code comes
with machine-checked proofs. It is [proved](compiler/PROOFS.md) that when the checker accepts a board,
no two nets are too close, tracks, drills and rings are within limits, every
pin has exactly one net or a reason to have none, and each net is really
connected. The placer and router are not trusted. Their work goes through the
same checker.

The proof starts at a list of shapes in whole nanometres. Turning your text into
that list, the voltage checks and most rules are tested, not proved. The
[tests](conformance/README.md) are 215 boards, each limit tried exactly at the
edge and 1 nm past it, and random ones, with KiCad as a second opinion.

## Try it

It builds on x86-64 Linux, with [Bazel](https://bazel.build) and
[Rust](https://rustup.rs). Put Rattle beside it and
[build that first](https://github.com/anthropics/rattle/blob/main/rattle/README.md#building-from-source).

```sh
git clone https://github.com/anthropics/rattle
(cd rattle/rattle && ./bootstrap.sh)      # four to six hours, once

git clone https://github.com/dberget/pcbl && cd pcbl
make native
compiler/target/release/pcbl build compiler/examples/hello.pcbl --out hello
```

Open `hello/board.html` to follow every track back to its line of source, and
`hello/board.kicad_pcb` in KiCad to make files for a factory.

## Status

An experiment and a powerful toy. **No PCBL board has been manufactured yet**,
so have someone who knows check a board before you order it. It does not look
at current, heat or signal speed. There is no text on the board, no mounting
holes and no slotted pads yet, and the pads of every part have to be written down once.

## Read on

| | |
|---|---|
| [LANGUAGE.md](LANGUAGE.md) | The language |
| [compiler/PROGRAMMING.md](compiler/PROGRAMMING.md) | Functions, loops, units |
| [compiler/INTENT.md](compiler/INTENT.md) | Placing and routing by intent |
| [compiler/README.md](compiler/README.md) | How the compiler works |
| [compiler/PROOFS.md](compiler/PROOFS.md) | What is proved, and what is not |
| [conformance/](conformance/README.md) | The tests |

Apache 2.0.
