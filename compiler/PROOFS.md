# What is proved

The compiler is written in Rust and is not proved. Before writing a board, it passes
the result to a separate program, `copper_check`, as lists of integers. That program is
written in [Rattle](https://github.com/anthropics/rattle) and has machine-checked
proofs. If it rejects a list, the compiler reports an error and writes no board.

The specifications are in [copper_check/specs](../copper_check/specs) and
[geometry/specs](../geometry/specs), the proofs beside them in `proofs`.

Each list is saved next to the board and can be checked separately:

```sh
./copper_check blinker/board.tpc     # 0 accepted, 1 rejected, 2 invalid input
./pcbl replay blinker.pcbl --out blinker
```

`replay` compiles the source again, compares every file byte for byte and runs the
checker again. `board.kicad_pro` is not compared, because KiCad rewrites it. It does not authenticate the source or the files.

All fields are decimal numbers separated by white space, unsigned and of 32 bits.
Lengths are in nanometres and indices start at 0, except for layers, which start at 1.

## Clearance: board.tpc

`TPC1 clearance count`, then for each piece `x0 y0 x1 y1 radius layer net`: a line
with a round end on both sides. Every shape is cut into such pieces.

Proved: it accepts only if every two pieces on one layer that belong to different
nets are at least the clearance apart, and it never rejects a list where all of them
are. It sweeps the board from left to right and skips distant pairs. The proof covers
that optimization.

## Widths, drills and rings: board.tpd

`TPD1 width drill ring count`, then for each feature `kind span drill`. Kind is 0 for
a track.

Proved: it accepts exactly if every track is wide enough, every drill large enough
and every ring around a drill thick enough.

## Pin assignment: board.tpp

`TPP1 pins nets claims`, then for each claim `pin net reason`. The net counts from 1,
or is 0 for an unused pin. The last field is the length of the reason in bytes, or 0
for a pin on a net.

Proved: acceptance means that every pin has exactly one claim, which names one net or
gives a reason, and never both.

## Pad positions and nets: board.tpa

The same claims, the number of pads in each list and the mask of the back layer, then two
lists of pads.

1. As the parts declare them: pin, the part's x, y and quarter turns, with 4 more if it is
   on the back, the pad's own x
   and y with 2^31 added, width, height, shape, corner radius, drill and a mask of
   layers.
2. As they are on the board: pin, net, x, y, width, height, shape, corner radius, drill
   and mask.

Last comes one pad for each pin, to show that it has one.

Proved: acceptance means that both lists have the same pads, each one where its part's
place and turn put it, with the same shape, drill and layers, on the net of its pin. For a
part on the back they are mirrored, and pads without a hole are on the opposite layer.

## Connectivity and isolation: board.tpr

The pads again, then every feature and every piece of copper, with a path. Each
feature names the feature that it hangs on and the two pieces that touch. Each piece
names the piece before it within its own feature.

Proved: acceptance means that any two pieces of copper on one net are joined by a chain of
real contacts, through tracks, pads, pours and the walls of drilled holes, and that no
piece touches another net. The compiler supplies the paths and the checker verifies
each step.

## Placement and routing requests: board.tpi

Written if a board places or routes by intent, has an `edge_clearance`, or has net
classes stricter than the `fab` limits. It is described in
[INTENT.md](INTENT.md#verified-layout-acceptance).

Proved: parts are where `near`, `between`, `on edge` and `rotate` asked, tracks have
the width that was asked for, via budgets hold, and nothing enters an area to avoid. All copper keeps the
clearance and width of its net class and the distance to the edge.

## Limits of the proofs

- They start from the integer lists. Errors in parsing or in converting shapes are not
  covered. The [conformance tests](../conformance/README.md) cover those, together with
  KiCad's checks on the exported file.
- Copper is modelled as drawn and holes as fully plated. Manufacturing variation is not
  modelled.
- Voltages, logic levels, custom rules, and distances between parts and between holes
  are tested, not proved.
