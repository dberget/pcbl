# What is proved

The compiler is ordinary Rust. It does the reading, placing, routing and drawing,
and none of that is proved. Before it writes a board, it hands its result to a
separate program, `copper_check`, as lists of whole numbers. That program is written
in [Rattle](https://github.com/anthropics/rattle), and proofs that a machine has
checked say what its yes means. If it says no, there is no board.

The specifications are in [copper_check/specs](../copper_check/specs) and
[geometry/specs](../geometry/specs), the proofs beside them in `proofs`.

Each list is saved next to the board. You can ask the checker about any of them:

```sh
./copper_check blinker/board.tpc     # 0 is yes, 1 is no, 2 is not a list
./pcbl replay blinker.pcbl --out blinker
```

`replay` compiles the source again, compares every file byte for byte and asks the
checker again. It shows that a board comes from a source. It does not say who wrote
either of them.

All fields are decimal numbers separated by white space, unsigned and of 32 bits.
Lengths are in nanometres and indices start at 0, except for layers, which start at 1.

## Copper that is far enough apart: board.tpc

`TPC1 clearance count`, then for each piece `x0 y0 x1 y1 radius layer net`: a line
with a round end on both sides. Every shape is cut into such pieces.

Proved: it says yes only if every two pieces on one layer that belong to different
nets are at least the clearance apart, and it never says no if all of them are. It
sweeps the board from left to right and skips pairs that are far apart, and the
proof covers that shortcut.

## Widths, drills and rings: board.tpd

`TPD1 width drill ring count`, then for each feature `kind span drill`. Kind is 0 for
a track.

Proved: it says yes exactly if every track is wide enough, every drill large enough
and every ring around a drill thick enough.

## Every pin accounted for: board.tpp

`TPP1 pins nets claims`, then for each claim `pin net reason`. The net counts from 1,
or is 0 for an unused pin. The last field is the length of the reason in bytes, or 0
for a pin on a net.

Proved: a yes means that every pin has exactly one claim, which names one net or
gives a reason, and never both.

## Every pad in its place: board.tpa

The same claims, then two lists of pads.

1. As the parts declare them: pin, the part's x, y and quarter turns, the pad's own x
   and y with 2^31 added, width, height, shape, corner radius, drill and a mask of
   layers.
2. As they are on the board: pin, net, x, y, width, height, shape, corner radius, drill
   and mask.

Last comes one pad for each pin, to show that it has one.

Proved: a yes means that both lists have the same pads, each one where its part's
place and turn put it, with the same shape, drill and layers, on the net of its pin.

## Nets that are joined, and only those: board.tpr

The pads again, then every feature and every piece of copper, with a path. Each
feature names the feature that it hangs on and the two pieces that touch. Each piece
names the piece before it within its own feature.

Proved: a yes means that any two pieces of copper on one net are joined by a chain of
real contacts, through tracks, pads, pours and the walls of drilled holes, and that no
piece touches another net. The compiler proposes the paths. The checker does not
trust them and tests each step.

## Requests that were kept: board.tpi

Written if a board places or routes by intent. It is described in
[INTENT.md](INTENT.md#verified-layout-acceptance).

Proved: parts are where `near`, `between`, `on edge` and `rotate` asked, tracks have
the width that was asked for, via budgets hold, and nothing enters an area to avoid.

## Where the proofs stop

- They begin at the numbers. If the compiler misread the source or cut a shape into the
  wrong pieces, the checker would judge the wrong board. The
  [conformance tests](../conformance/README.md) guard that part, with KiCad's own
  checks on the finished file.
- Copper is taken as drawn, and the walls of holes as perfectly plated. Drills that
  wander, etching and other things that happen in a factory are not in it.
- Voltages, logic levels, your own rules, and distances to the edge, between parts and
  between holes are tested, not proved.
