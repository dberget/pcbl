# The PCBL language

A `.pcbl` file describes a circuit board as text: the parts, the wiring, the
layout and the rules it must obey. Compiling it either says what is wrong or
gives a checked board, a page to look at and a KiCad file.

```sh
pcbl build board.pcbl --out board                             # one file
pcbl build contract.pcbl --layout layout.pcbl --out board     # or two
```

It returns 0 for a board and 1 for a mistake, and then writes nothing. Start with
[hello.pcbl](compiler/examples/hello.pcbl) or the larger
[blinker.pcbl](compiler/examples/blinker.pcbl).

This page is about boards. [Functions, loops and units](compiler/PROGRAMMING.md)
and [placing and routing by intent](compiler/INTENT.md) have their own.

## Principles

1. **Nothing is ignored.** A clause that the compiler does not know is an error.
   A board never passes with a rule left out.
2. **Every pin is used exactly once.** Each pin of each part goes on one net or is
   marked `unused` with a reason. Forgetting one, or using one twice, does not
   compile.
3. **Exact numbers.** Every length has a unit and must be a whole number of
   nanometres. No pass or fail depends on floating point.
4. **Logic and copper are separate.** A `net` says what should be joined, a `route`
   draws copper, and the checker compares the two.

## A file

A file has one `fab` block, a `circuit` and its `layout`, and any number of
`netclass`, `part`, `module` and `rule` blocks. Blocks come before what uses them.
Comments start with `//`. Lengths are in `mm`, `um` or `µm`, `nm` and `mil`.

`board` is a shorthand for a circuit and its layout in one block. It has no
`size` or `edge_clearance`.

### Two files, for boards that others draw

The circuit, its parts, limits and rules can be in one file, the contract, and the
layout in another. A layout may only place parts and draw copper. It cannot add a
net, change a value or touch a rule, so whoever writes it, a person or an agent,
has to meet the contract as it is. Keep the contract where they cannot change it.

```pcbl
circuit Blinker {
    size           <= 30 x 25 mm;       // the layout picks a size within this
    edge_clearance >= 0.3 mm;           // copper to the board's edge

    use U1: Timer555 "555";
    use J1: Header2;
    place J1 at (3, 5.8) mm;            // fixed, so the layout cannot move it

    net VCC: Power { J1.1, U1.VCC }
    unused U1.CTRL: "Internal divider sets the threshold";
}

layout Blinker 26 x 20 mm {
    place U1 at (15, 10) mm;
    route VCC 0.5 mm on F.Cu: J1.1 -> (U1.VCC.x, J1.1.y) -> U1.VCC;
}
```

Without `size` and `edge_clearance`, nothing limits them. Say how close copper may
come to the edge. The router uses all the room that it is given.

## fab: the factory's limits

The first five are required.

```pcbl
fab Example {
    min_trace_width:  0.127 mm;
    min_clearance:    0.127 mm;
    min_via_drill:    0.3 mm;
    min_annular_ring: 0.13 mm;
    copper_layers:    2;           // even, 2 to 32
    min_hole_spacing: 0.25 mm;     // between any two holes, even on one net
    min_part_spacing: 0.25 mm;     // between pads and bodies of different parts
    via_in_pad:       allowed;     // leave out to refuse them
}
```

Without the two spacings, only holes or parts that overlap are refused.

## netclass: stricter limits for some nets

```pcbl
netclass Power {
    trace_width       >= 0.4 mm;
    clearance_to(any) >= 0.2 mm;
}
```

## part: pins and pads

```pcbl
part Timer555 {
    kind: ic;                      // ic resistor capacitor inductor led diode connector other
    body 3.9 x 4.9 mm;             // or: body 4 x 2 mm at (1, 0) mm;
    pin 8 VCC: Power;              // Input Output Bidirectional Passive Power
    pad 8 at (2.7, -1.905) mm rect 1.55 x 0.6 mm;
    hole at (0, 1) mm diameter 0.6 mm;
}
```

Pads are `rect`, `oval`, `circle 1.7 mm` or
`roundrect 1.6 x 0.3 mm radius 0.075 mm`. They are on the front, on the back with
`back` at the end, or through the board with `drill 1 mm`. A `hole` has no copper,
such as for a locating pin. A pin can have several pads. A pin without a pad, or a
pad without a pin, does not compile.

Place a part with a value in quotes, `"555"`, or with a real one:
`use R1: R0805 4.7 kOhm;`. A resistor in farads does not compile.

## Voltages

Pins can say what they give and what they take. A net that carries more than a pin
on it accepts does not compile.

```pcbl
pin 1 VIN: Power accepts 4 to 12 V;
pin 2 VOUT: Power drives 3.3 V +- 2%;
pin 3 IN: Input accepts 0 V to VCC + 0.3 V;     // follows the pin VCC
pin 4 OUT: Output drives 0 V to VCC;

net VIN at 5 V +- 10% { J1.1, U1.VIN }
```

A part can be `rated 16 V;`, the most between any two of its pins. If two chips
share a supply, its tolerance counts the same for both. Otherwise the worst cases
are compared.

Voltages come from the pin that drives a net, or from `at` on the net. They are not
worked out through resistors or other parts. If a limit depends on a net whose
voltage is not known, it does not compile until the net says.

### Logic levels

`low` and `high` after `drives` give the most that a low and the least that a high
can be. After `accepts`, they give the most that reads as low and the least that
reads as high. Datasheets call them VOL, VOH, VIL and VIH.

```pcbl
pin 3 IN:  Input  accepts 0 V to VCC low 0.3 x VCC high 0.7 x VCC;
pin 4 OUT: Output drives  0 V to VCC low 0.4 V high VCC - 0.4 V;

net CLK at 0 to 3.3 V low 0.4 V high 2.9 V { J2.3, U12.SCLK }
```

Whatever drives a net has to be understood by every input on it, in the worst case.
An input that always reads the same, such as one tied to a supply, needs no levels.
Levels do not pass through a resistor, so say them on the net behind it.

Pins without limits are not checked, and nothing says so. Not checked at all are
current, pull-up resistors and rise times.

## Placement and copper

```pcbl
layout Blinker 26 x 20 mm {
    place U1 at (15, 10) mm;
    place R1 at (21.5, 7.365) mm rotate 270;

    route VCC 0.5 mm on F.Cu: J1.1 -> (J1.1.x, 3.5 mm) -> (R1.1.x, 3.5 mm) -> R1.1;
    via VCC at (U1.RESET.x, 14 mm) size 0.8 mm drill 0.4 mm;
    pour GND on B.Cu;
}
```

The origin is the top left corner, with y pointing down. Parts turn
counter-clockwise as seen on screen, about their own origin:

| rotate | a pad at (x, y) lands at | a pad at (-1, 0) is |
|---|---|---|
| 0 | (x, y) | left |
| 90 | (y, -x) | below |
| 180 | (-x, -y) | right |
| 270 | (-y, x) | above |

Pins are named by number or name. A point can take its coordinates from a pin, as in
`(U1.VCC.x, C2.1.y + 1 mm)`, so that routes follow a part when it moves. In such a
point every plain number needs its own unit.

Layers are `F.Cu`, `B.Cu` and between them `In1.Cu`, `In2.Cu` and so on. A route
stays on one layer. To change, end it, put a `via` there and start another. Tracks
and vias of one net can meet anywhere, but they have to meet properly: the middle
line of a track, or the center of a via or pad, has to reach the other copper. A
track that only grazes a pad is refused.

A `pour` fills the rest of a layer with one net. Pads are joined to it by four
spokes, or fully with `pour GND on B.Cu solid;`. A layer can have one. The KiCad
file has the copper that was checked, so do not refill it there.

Instead of coordinates you can say what you want, and the compiler finds them. See
[INTENT.md](compiler/INTENT.md).

```pcbl
place C2 near U1.VCC within 3 mm;
route all { width: 0.3 mm; }
```

## module: a circuit to reuse

A module is written once and used as often as needed. Its ports are the nets that go
on outside. [supplies.contract.pcbl](compiler/examples/supplies.contract.pcbl) is a
complete example.

```pcbl
module Supply3V3(cap: text) {
    use U1: Regulator "3.3 V";
    use CIN: C0805 cap;
    use COUT: C0805 cap;

    port VIN: Power { U1.VIN, U1.EN, CIN.1 }
    port GND: Power { U1.GND, CIN.2, COUT.2 }
    port OUT: Power { U1.VOUT, COUT.1 }
    unused U1.NC: "Not connected inside the regulator";

    rule capacitors_close {
        forall ic in block.ics, p in ic.power_pins where p.net != GND:
            exists c in block.capacitors where c.connects(p.net, GND):
                distance(p.pad, c.pad_on(p.net)) <= 3 mm;
    }
}

use A: Supply3V3(cap: "1u");                       // in a circuit
net V5: Power at 4.75 to 5.25 V { JIN.1, A.VIN }
```

A module needs a layout, in its own coordinates and without a size. Placing a block
puts down its parts and copper, moved and turned as one.

```pcbl
layout Supply3V3 {
    place U1 at (0, 0) mm;
    place CIN at (-3.6, -1.95) mm rotate 90;
    place COUT at (3.6, -1.95) mm rotate 90;
    route VIN 0.5 mm on F.Cu: CIN.1 -> U1.VIN;     // and so on
}

layout Supplies 34 x 22 mm {
    place A at (17, 7) mm rotate 180;
    route V3 0.5 mm on F.Cu: A.COUT.1 -> JA.1;
}
```

- Its parts are ordinary parts, named `A.U1` and `A.CIN`. Blocks are written out in
  full before anything is checked, so a block cannot hide anything.
- In the circuit a block is wired through its ports only. Each port goes on one net
  or is `unused` with a reason. Voltages follow the net through the port.
- If a port names a net class, the net outside must have the same one.
- A rule in a module covers each block by itself, and says `block` where other rules
  say `board`.
- Parameters are `text`, for values. For anything else, use a
  [function](compiler/PROGRAMMING.md) that writes the declarations.
- Blocks have fixed coordinates. A module cannot contain blocks of another.

## rule: conditions of your own

```pcbl
rule decoupling {
    forall ic in board.ics, vcc in ic.power_pins where vcc.net != GND:
        exists cap in board.capacitors where cap.connects(vcc.net, GND):
            distance(vcc.pad, cap.pad_on(vcc.net)) <= 3 mm;
}
rule crystal { distance(U1.XIN.pad, Y1.1.pad) <= 5 mm; }
```

| Value | Properties |
|---|---|
| `board` | `pins` `power_pins` `parts` `nets` `ics` `capacitors` `resistors` `inductors` `leds` `diodes` `connectors` |
| part, such as `U1` | `pins` `power_pins` `pad` `ref` `value`, or a pin by name or number |
| pin | `dir` `net` `pad` `part` `name` |
| net, such as `GND` | `pins` `name` |

- `connected(pin)`: another pin is on its net. Copper that joins them is always
  checked.
- `explicitly_terminated(pin)`: it is marked `unused`.
- `part.connects(net, net)`: it has a pin on each of two different nets.
- `part.pad_on(net)`: its pads on that net.
- `distance(pad, pad)`: between their centers, for the nearest pair.

Operators are `!`, `&&`, `||`, `==`, `!=`, `<`, `<=`, `>`, `>=` and brackets. A rule
holds one condition. If it fails, the message names each case and the distance that
was measured.

## What is checked, and by what

| Check | Decided by |
|---|---|
| Clearance on every layer, for the fab and each class | Rattle, proved |
| Track width, drill and annular ring | Rattle, proved |
| One net, or one reason to have none, for every pin | Rattle, proved |
| Every pad where its part puts it, on the net of its pin | Rattle, proved |
| Each net joined from end to end, and to no other | Rattle, proved |
| Placement and routing requests kept | Rattle, proved |
| Joints that only graze, loose ends, board edge, holes, part spacing, vias in pads | Compiler, tested |
| Voltages, logic levels, ratings and rules | Compiler, tested |
| Turning the text into shapes, and writing the KiCad file | Compiler, tested |

The proofs are about lists of whole numbers. [PROOFS.md](compiler/PROOFS.md) says
what those lists hold, and where each proof stops.

## Not in the language yet

- Curved tracks, slots, custom pad shapes and mounting holes.
- Pours over part of a layer.
- Boards that are not rectangles.
- Text on the board.
- Taking parts from KiCad's libraries.
- Current, impedance, differential pairs and matched lengths.
