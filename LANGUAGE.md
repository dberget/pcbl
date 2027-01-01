# The PCBL language

A `.pcbl` file describes a circuit board as text: the parts, the wiring, the
layout and the rules it must obey. The compiler checks it and
writes a KiCad file and an HTML view of the board.

```sh
pcbl build board.pcbl --out board                             # one file
pcbl build contract.pcbl --layout layout.pcbl --out board     # or two
```

It returns 0 on success. On an error it returns 1 and writes no files. Start with
[hello.pcbl](compiler/examples/hello.pcbl) or the larger
[blinker.pcbl](compiler/examples/blinker.pcbl).

See also [functions, loops and units](compiler/PROGRAMMING.md) and
[placement and routing requests](compiler/INTENT.md), and
[bringing in a KiCad board](#from-kicad-and-back).

## Principles

1. Unknown clauses are errors.
2. Every pin is on exactly one net, or marked `unused` with a reason.
3. Every length has a unit and is a whole number of nanometres. Checks use integer
   arithmetic.
4. A `net` states what is connected. A `route` draws copper. The checker compares
   them.

## A file

A file has one `fab` block, a `circuit` and its `layout`, and any number of
`netclass`, `part`, `module` and `rule` blocks. Blocks come before what uses them.
Comments start with `//`. Lengths are in `mm`, `um` or `µm`, `nm` and `mil`.

`board` is a shorthand for a circuit and its layout in one block. It has no
`size` or `edge_clearance`.

### Separate contract and layout

The circuit, parts, limits and rules can be in one file (the contract) and the layout
in another. A layout file can only place parts and draw copper. It cannot change nets,
values, limits or rules.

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

`size` and `edge_clearance` are optional. Without `edge_clearance`, the router can
place copper at the edge of the board.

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
    kind: ic;                      // ic resistor capacitor inductor led diode connector mount other
    body 3.9 x 4.9 mm;             // or: body 4 x 2 mm at (1, 0) mm;
    pin 8 VCC: Power;              // Input Output Bidirectional Passive Power
    pad 8 at (2.7, -1.905) mm rect 1.55 x 0.6 mm;
    hole at (0, 1) mm diameter 0.6 mm;
    height 1.75 mm;                // only needed for a case
}
```

Pads are `rect`, `oval`, `circle 1.7 mm` or
`roundrect 1.6 x 0.3 mm radius 0.075 mm`. They are on the front, on the back with
`back` at the end, or through the board with `drill 1 mm`. A `hole` has no copper,
such as for a locating pin. A pin can have several pads. A pin without a pad, or a
pad without a pin, does not compile.

Place a part with a value in quotes, `"555"`, or with a real one:
`use R1: R0805 4.7 kOhm;`. A resistor in farads does not compile.

`pcbl part` writes a part from KiCad's libraries, to be pasted into the source:

```sh
pcbl part ATtiny1614-SS --as Mcu
pcbl part --footprint Button_Switch_THT:SW_PUSH_6mm --as Button
```

It finds the libraries of an installed KiCad, or takes `--symbols DIR` and
`--footprints DIR`. KiCad has no voltages, so `drives` and `accepts` have to be added from
the datasheet. Footprints with slots, odd angles or custom shapes are refused.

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
share a supply, both see the same voltage at any time, so `0 V to VCC` drives
`0 V to VCC` at any tolerance. Otherwise the worst cases are compared.

Voltages come from the pin that drives a net, or from `at` on the net. They are not
worked out through resistors or other parts. If a limit depends on a net whose
voltage is not known, it does not compile until the net says.

### Pools: let the compiler choose the pin

Many pins of a chip can do the same job. A `pool` names them, and a net asks for one
with the name of the pool.

```pcbl
part Mcu {
    pin 2 PA4: Bidirectional;        // and so on
    pool KEY: PA1, PA2, PA3, PA4;
    pool OUT: PA1, PA2, PA3, PA4 drives 0 V to VCC low 0.6 V high VCC - 0.6 V;
}

net LAMP { U1.OUT, R1.1 }            // in a circuit
net KEY1 { U1.KEY, SW1.1 }
```

After placing the parts, the compiler routes up to 24 promising choices and keeps the
one with the shortest tracks and fewest vias. It prints the pins that it took and
writes them to `board.plan.json` and the firmware header. A pin can be in several
pools. What a pool `drives` or `accepts` holds for the chosen pin. Pins of a pool that
no net gets count as unused, if the part has at least one pin from a pool. Name a pin
instead to keep it where it is. Pools work for parts of the circuit, not inside modules,
and tracks drawn by hand cannot name them. [piano](sim/examples/piano) uses pools.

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

Pins without limits are not checked, and the compiler does not list them. Pull-up
resistors and rise times are not checked.

### Connections that do nothing

These do not compile:

- a net with only one pin on it, unless that is the pin of a connector. Write
  `unused U1.PB3: "Free";` for a pin that is meant to be alone.
- a part with two pins, such as a resistor or a key, that has both on one net.
- an LED with its pin `A` or `Anode` on the lowest voltage of the board.

### Current and heat

```pcbl
rated 20 mA;                 // in a resistor, LED or diode
rated 100 mW;                // in any part
drops 1.8 to 3.4 V;          // what an LED or a diode loses at the current you want

pin 1 VIN: Power accepts 4 to 6 V draws 0.1 mA;
pin 5 VOUT: Power drives 3.3 V +- 2% from VIN up to 600 mA;
pin 3 OUT: Output drives 0 V to VCC up to 20 mA;

net V5 at 4.4 to 5.5 V up to 500 mA { J1.1, U1.VIN }
```

The compiler takes the worst case of all voltages and tolerances at once. It refuses a
board where something gets more than it is good for, and writes what it found to
`board.power.csv`. A regulator that switches is written `from VIN at 85%`.

- Resistors are 5% if their value does not say it, as in `"4k7 1%"`.
- What a supply has to give is known only if every supply pin on it says what it
  `draws`. If one does not, a limit on that supply does not compile.
- What a chip gives through its outputs is added to what it draws.
- A net between resistors and LEDs needs no voltage. If a chip or a plug is on it, it
  counts as anything from the lowest to the highest voltage of the board.
- The result is exact for parts in one line. In other circuits it can be too high.
- Without `drops`, an LED counts as losing nothing.
- Nothing limits a net behind a coil, or behind a capacitor on a net that switches, until
  the net says its voltage.

These currents also set how wide tracks have to be. A net gets at least the width that
keeps a track within 10 °C of the board, by the formula of IPC-2221 for copper of 35 µm:
0.12 mm for 0.5 A, 0.3 mm for 1 A, 0.79 mm for 2 A, and 2.61 times that on boards with
inner layers. `route all { width: ...; }` gives way to it, and a narrower track drawn by
hand does not compile. The compiler works out the width, and Rattle checks that every
track has it. Vias are not checked for current. What goes on through a plug is known only
in a `product`, or if the pin of the plug `draws` it.

Not counted: start-up, short circuits, diodes that break through, input leakage and heat in
transistors. A cable with a `gauge: 28 AWG;` loses voltage on the way there
and back, and a chip behind it has to get along with what is left.
If no pin drives a net of a cable, the board that writes `up to` on it has the supply.
The shift of the ground between the two boards is not compared with logic levels.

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

With `back` at the end, a part is on the back of the board. Seen from the front it is
mirrored from left to right, so a pad at (x, y) is first at (-x, y), and then turned as
in the table. Its pads are on `B.Cu`, and those with a hole stay on all layers.

```pcbl
place C1 at (5, 8) mm rotate 90 back;
place C2 near U1.VCC within 2 mm back;
```

Parts on opposite sides can be right behind each other, unless one of them has holes. A
block cannot be on the back, but parts in its layout can.

Pins are named by number or name. A point can take its coordinates from a pin, as in
`(U1.VCC.x, C2.1.y + 1 mm)`, so that routes follow a part when it moves. In such a
point every plain number needs its own unit.

Layers are `F.Cu`, `B.Cu` and between them `In1.Cu`, `In2.Cu` and so on. A route
stays on one layer. To change, end it, put a `via` there and start another. Tracks
and vias of one net can meet anywhere. The center line of a track, or the center of a
via or pad, has to reach the other copper. Contact at the rim only is an error.

A `pour` fills the rest of a layer with one net. Pads are joined to it by four
spokes, or fully with `pour GND on B.Cu solid;`. The KiCad file has the copper that was
checked, so do not refill it there.

A pour can also fill a part of a layer, as a rectangle or with any outline that does not
cross itself. Its corners can follow pins, as in routes:

```pcbl
pour V5 on F.Cu from (2, 3) mm to (10, 8) mm;
pour VIN on F.Cu in (12, 3) mm -> (18, 3) mm -> (18, 9) mm solid;
pour SW on B.Cu from (L1.1.x - 2 mm, L1.1.y - 1 mm) to (U1.SW.x + 1 mm, U1.SW.y + 1 mm);
pour GND on F.Cu;
```

Where pours meet, the one written first takes the place and the next keeps its clearance,
also if both are of one net. So write the one for the whole layer last. Slanted sides are
filled in steps of at most 0.2 mm that stay inside the outline.

The compiler can also choose coordinates. See [INTENT.md](compiler/INTENT.md).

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

- Its parts are named `A.U1` and `A.CIN`. Blocks are expanded before checking, so all
  checks apply to them.
- In the circuit a block is wired through its ports only. Each port goes on one net
  or is `unused` with a reason. Voltages follow the net through the port.
- If a port names a net class, the net outside must have the same one.
- A rule in a module covers each block by itself, and says `block` where other rules
  say `board`.
- Parameters are `text`, for values. For anything else, use a
  [function](compiler/PROGRAMMING.md) that writes the declarations.
- Blocks have fixed coordinates. A module cannot contain blocks of another.

## product: several boards and their cables

```pcbl
product Station {
    board BASE: "base.contract.pcbl" layout "base.layout.pcbl";
    board HEAD: "head.contract.pcbl" layout "head.layout.pcbl";

    cable W1: BASE.J2 to HEAD.J1 {
        length: 300 mm;
        pins: straight;
    }
}
```

`pcbl build station.product.pcbl --out DIR` builds and checks each board in a folder
of its own. Then it joins them at the cables and checks the voltages and logic levels
of the whole. It writes `wires.csv` with every wire, a drawing of all boards, and one
netlist, on which the [simulator](sim/README.md) can run the firmware.

`pins: straight` joins pin 1 to pin 1, and `flipped` joins pin 1 to the last. For any
other order, write each wire, as in `wire 1 to 3;`, by the number or name of the pin.
A cable is refused if

- a pin of its connectors has no wire, unless it says `unused HEAD.J1.4: "reason";`
- it has no wire at 0 V, unless it says `isolated: "reason";`
- it joins `SDA` to `SCL`, when both boards have both. `cross TX to RX;` allows one
- it joins two nets of one board
- the boards say different things about the voltage of a net.

A supply that comes from another board is declared on the net, such as
`net V3V3: Power at 3.0 to 3.6 V`. The product checks that the other board keeps to it.
These checks are done by the compiler and tested, not proved. The voltage that is lost
along a cable is not calculated. [station](sim/examples/station) is a complete example.

### case: a box to print

```pcbl
case BOX: BASE {
    open P.J1 on left by 2 mm;    // room for the plug around the socket
    open SW1 on lid;
}
```

This writes `BOX.tray.stl` and `BOX.lid.stl` for a 3D printer, and `BOX.html` to look
at them. The tray has a post under each screw of the board, and the lid is held by a
rim that goes inside the walls. An opening follows its part: when the part moves, the
opening moves with it. Sides are `left`, `right`, `top`, `bottom` and `lid`.

A screw is a part of kind `mount`. It has a hole and no pins, and no copper comes under
its body. The other parts need a `height` above the board.

```pcbl
part ScrewM3 { kind: mount; body 6 x 6 mm; hole at (0, 0) mm diameter 3.2 mm; }
```

| In a `case` | If it is not given |
|---|---|
| `wall`, thickness of walls, floor and lid | 2 mm |
| `gap`, between the board and the walls | 0.5 mm |
| `below`, under the board | 4 mm |
| `above`, over the board | from the highest part without an opening in the lid |
| `board`, thickness of the board | 1.6 mm |

A case is refused if a part runs into it, if a connector has no opening and no
line such as `closed J1: "only for programming";`, if a part is more than 3 mm from the wall with its opening, or if the board has fewer than
two screws. Parts count as boxes of their body and height. No case has been printed yet.

### bracket: motors and boards on one print

```pcbl
thing Nema17 {                          // bought, seen from the side with the shaft
    size 42.3 x 42.3 x 40 mm;           // across, up, and how far it goes back
    boss 22 x 2 mm;                     // the collar: its diameter, and how far it stands out
    shaft 5 x 24 mm;
    screws 31 x 31 mm diameter 3 mm;    // four, around the middle
    weight 280 g;
    torque 160 mNm at 300 rpm;          // from its data sheet, at the speed that is needed
}

bracket ARM {
    fix MOTOR: Nema17 on back;
    fix BASE on floor by 6 mm;          // a board, 6 mm above the floor
    material: PETG;                     // or PLA, if nothing is written
}
```

A bracket has a `floor`, a `back` or both. There are no coordinates: the compiler tries
several arrangements and keeps the smallest one in which nothing touches anything else and a
screwdriver reaches every screw of a board. Then it draws the plates around that, with a post
under each screw of a board and holes for the shaft, collar and screws of a thing. It writes
`ARM.stl` and `ARM.html`. `thick` of the plates is 4 mm and `room` between things 3 mm, if
nothing else is written.

An arm turns with a shaft:

```pcbl
    arm HAND on MOTOR {
        length: 45 mm;                  // from the middle of the shaft to the tip
        from -150 to 150 deg;           // 0 is up, and it counts like a clock, seen from the shaft's end
        carries 50 g;                   // at its tip
        moves 90 deg in 0.5 s;          // from rest to rest, the fastest move
    }
```

It is printed too, as `HAND.stl`, with `width` 12 mm and `thick` 6 mm if nothing else is
written. The compiler checks every angle of the range against the other things, the boards, the
other arms at any of their angles, and the table that the floor stands on. If the arm hits one,
the compiler moves things up or apart until it does not, and refuses the bracket if that does
not help. The page has a slider that turns the arms.

With `weight`, `torque`, `carries` and `moves` it also checks:

- **The motor.** What it takes to hold the arm and its load at the worst angle of the range, and
  to speed them up for the move. The motor has to give twice that.
- **The arm.** That it does not break with the load, or with all of the motor's torque if
  something stops it. And that it does not sag so far that it uses up half of the free room.
- **The back**, if there is a floor too. That it holds the weight of the things on it, without
  leaning by more than half of `room`.

If an arm is too weak, the message names the width or thickness that would hold. The sums are
those for a bar held at one end. Printed PLA is taken to bear 12 MPa and PETG 10 MPa, about a
quarter of what they yield at, with half of the stiffness of a [maker's data
sheet](https://www.matterhackers.com/r/xFvGl8), because plastic goes on giving way under a load
that stays. This holds for parts that are filled all the way. The figures for strength, creep and
margin are rules of thumb and have not been tested on a print. Without a `torque` only the arm is
checked, and without a `weight` the back is not.

The parts of a board need a `height`, as in a case. Not checked: how plugs and wires get there or
if an arm catches them, how the bracket itself is fixed and whether it tips over, the weight of
boards, what the load at the tip hits, the pull on the motor's bearings, and heat, which makes
plastic soft. An arm is only pressed onto its shaft. No
bracket has been printed yet.

## buy: which part to order

```pcbl
buy R0603 "1k": "C21190" "0603WAF1001T5E";
buy Mcu "ATtiny1614-SS": "C481364" "ATTINY1614-SSNR" rotate 270;
```

For each part with that value: the number in the catalogue of JLCPCB, which assembles
boards, and the number of the maker. `rotate` is the angle by which their picture is
turned against the `part` here. Parts without a line are not placed. The compiler does
not know whether a part fits its footprint, or whether it is in stock.

## rule: custom conditions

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

## From KiCad and back

```sh
pcbl import board.kicad_pcb > board.pcbl
```

This writes a finished KiCad board as one PCBL file, with every part, net, track and via
where it is. It then turns that file back into a KiCad board and compares: pads, holes,
tracks, vias, nets and the board's edge have to be the same to the nanometre, or there is
no output. Build the file as usual to check the board.

If something on the board cannot be said in PCBL, the import is refused, with all reasons
at once and where to find them:

```text
pad 1 has a slot or an offset hole · J101, USB701
a track is curved · (152.494224, 93.454224), (152.996446, 99.103554) and 177 more
an area keeps zones out · F.Cu B.Cu
```

- Names change where they have to: `/SDA` becomes `SDA`, with the old name behind it.
- KiCad's clearances come from the `.kicad_pro` file next to the board. Without one, 0.2 mm
  is used. The other limits in `fab` are the least on the board, so put your factory's there.
- Zones become pours, in the order of their priorities. PCBL fills them in its own way, so
  only the net, layer and outline are the same.
- Tracks that end at the rim of a pad are taken over, but `build` refuses them.
- Solder mask, paste, text and drawings are not taken over or compared.
- KiCad has no voltages. Without them the electrical checks have little to go by.

`pcbl freeze` writes down what the compiler chose:

```sh
pcbl freeze contract.pcbl --layout layout.pcbl > frozen.pcbl
```

It prints the file that has the layout, with coordinates in place of `near`, `auto` and
`route all`. The board stays the same, also when a later version of the compiler would
place or route it in another way, and single tracks can be changed by hand. It needs a
`layout` block, not a `board` block. If pins were chosen from pools, name them in the nets
first. Wishes such as `within 3 mm` are gone from a frozen layout and are not checked
anymore. Rules of the circuit still are.

## Checks

| Check | Decided by |
|---|---|
| Clearance on every layer, for the fab and each class | Rattle, proved |
| Track width, drill and annular ring | Rattle, proved |
| One net, or one reason to have none, for every pin | Rattle, proved |
| Every pad where its part puts it, on the net of its pin | Rattle, proved |
| Each net joined from end to end, and to no other | Rattle, proved |
| Placement and routing requests kept | Rattle, proved |
| Copper to the board's edge, if `edge_clearance` is given | Rattle, proved |
| Joints that only graze, loose ends, locating holes, hole spacing, part spacing, vias in pads | Compiler, tested |
| Voltages, logic levels, ratings and rules | Compiler, tested |
| Current and heat | Compiler, tested |
| Cables between boards, cases and brackets | Compiler, tested |
| Turning the text into shapes, and writing the KiCad file | Compiler, tested |

[PROOFS.md](compiler/PROOFS.md) describes the proofs and their limits.

## Not supported yet

- Curved tracks, slots and custom pad shapes.
- Areas that pours have to stay out of, and pours with curved outlines or holes in them.
- Boards that are not rectangles.
- Text on the board.
- Blocks on the back of the board, and parts at other angles than quarter turns.
- Impedance, differential pairs and matched lengths.
