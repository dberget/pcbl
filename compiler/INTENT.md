# Semantic placement and declarative routing

Start with [Blinker](examples/blinker.intent.pcbl). The circuit contract fixes
the supply connector, pin assignments and electrical rules. The layout can
leave every other location and all six routed nets to the compiler.

```pcbl
layout Blinker 26 x 20 mm {
    place U1 at center;
    place C2 near U1.VCC within 3 mm rotate 180;
    place R1 near U1.DISCH within 6 mm rotate 270;
    place R2 near U1.THRES within 6 mm rotate 270;
    place C1 near R2.2 within 5 mm rotate 270;
    place R3 near U1.OUT within 5 mm rotate 180;
    place D1 near R3.2 within 5 mm rotate 270;
    route all {}
}
```

Run these commands in the unpacked Linux package with fresh output directories.

```sh
./pcbl build examples/blinker.contract.pcbl --layout examples/blinker.intent.pcbl --out blink
./pcbl replay examples/blinker.contract.pcbl --layout examples/blinker.intent.pcbl --out blink
./pcbl build examples/intent.pcbl --out terminator
./pcbl build examples/crossing.pcbl --out cross
```

In a checkout, run `make native` and then `target/release/pcbl` in `compiler/`.

## Placement

A single-file board can declare the part and its placement together.
See the [four-channel terminator](examples/intent.pcbl) for generated parts.

```pcbl
place J1: Header on edge.left rotate 0;
place J2: Header on edge.right rotate 0;
place R1: ChipR 33 Ohm between J1.P3 and J2.P3;
place C1: ChipC 100 nF near J1.P1 within 4 mm rotate 270;
```

- Fixed coordinates such as `at (3, 5.8) mm` retain the default rotation of zero.
  Semantic placements try all quarter turns unless a rotation is supplied.
- `at center` puts the origin at the midpoint rounded down to whole nm.
  `auto` samples the board and favors short connections to placed parts.
- `on edge.left` aligns the footprint envelope at the edge clearance.
  Other choices are right, top and bottom. The default inset is fab min_clearance.
- `near` bounds Euclidean distance from the new component origin to a
  component origin or the center of a single physical pad. A separate circuit
  rule can impose a pad-to-pad limit, as Blinker does for C2.
- `between` samples strictly interior integer points on the anchor segment.
  A pin with multiple lands is ambiguous as an anchor.
- Forward references work. Cycles are rejected. Modules require fixed poses.
  A layout cannot move a contract-fixed component.

The solver uses conservative axis-aligned envelopes including the origin,
body and pads. It scores candidates by squared distance to the ideal location
and to already placed terminals. Search is bounded to 256 free parts, 128
poses per step and 1024 placement search nodes.

## Routing

The [crossover](examples/crossing.pcbl) uses a routing keepout and two layers.

```pcbl
keepout sense from (6, 3) mm to (8, 10) mm;
route A { width: 0.5 mm; prefer: F.Cu; max_vias: 0; avoid: sense; }
route B { width: 0.3 mm; prefer: B.Cu; max_vias: 2; }
```

- Put these statements at board or layout scope. A named request replaces
  the entire `route all {}` default. The wildcard skips nets with manual
  traces, vias or pours. Mixing manual and explicit automatic routing on
  one net is an error. A partially manual net still has to pass connectivity.
- Width defaults to the fabrication and class minimum rounded up to even
  nm. Explicit width must meet both minima and be even in nm. Layer
  preference is a soft cost, default F.Cu. The via cap applies across
  the net and defaults to four. Plated component holes can change layers.
- Each `avoid` excludes generated trace and via interiors from the named
  rectangle on all layers. Repeat it for more regions. Boundary contact
  is allowed. Keepouts are opt-in per request and leave placement, pads,
  manual copper and pours unchanged.
- Rectilinear A* searches pad axes and a grid of 0.25 mm or coarser.
  It charges for length, turns, layer preference and through vias. It grows
  a tree from the first pad, trying up to 16 target pads per step and
  250,000 states per search. It tries lower via budgets first and retries
  the reversed net order on failure. If that fails too, all nets are routed
  together: tracks may cross at first, and crossing costs more every round,
  most of all where it keeps happening. Pours are filled afterward.

### Ground on a plane

```pcbl
pour GND on B.Cu;
route GND {}
```

A net with a pour and a request of its own gets a short track and a via from each
pad that the pour does not reach. These come before all other nets. If the tracks of
other nets cut the pour into pieces, the compiler joins the pieces with tracks. `route
all` leaves nets with a pour alone, and `max_vias` does not count for them.

## Inspection and limits

Open board.html and select copper to inspect its source and path. The plan
in board.plan.json records semantic poses, routed centerline lengths, widths,
layers, via coordinates, keepouts and feature IDs into board.ir.json. Lengths
are sums of emitted planar segments and exclude barrel depth. The expand
command stops before geometry solving. Replay regenerates and compares
the plan along with the evidence and export.

If a part finds no room, the compiler starts again with the largest parts. If the
tracks do not fit, or a rule about a distance fails, it tries up to 16 other
placements of the parts that you left to it. Parts that take more area than the
board has are refused at once. A failed search does not
establish infeasibility. Try fixing a critical pose or routing a difficult net manually.

## Verified layout acceptance

Build and replay require board.tpi whenever a design uses a semantic
placement, a route request or a bypass witness. Run the checker directly
with `./copper_check blink/board.tpi`. Exit 0 means accepted. Use replay
to bind the evidence to the original source and the other artifacts.

The Rattle function `intent_contract` in copper_check/src/main.rt proves
the following implications of acceptance on one shared set of TPR3 records.
The predicates live in copper_check/specs/Lib.antt. Loop invariants in
copper_check/proofs/Invariants.antt quantify over all processed rows.

- Every component satisfies its normalized goal and requested rotation.
  Every pad agrees with its owner's origin and rotation and lies inside
  the supplied envelope. Free components fit inside the board inset
  and maintain envelope spacing against every other component, except
  between one that is only on the front and one only on the back. Those
  sides agree with the turn and with the layers of the pads.
- Near uses squared distance to the anchor. Between requires zero distance
  to the closed segment and inequality with both endpoints. Each bypass
  witness identifies distinct same-net physical pads within the limit.
- Every requested net has the prescribed width on every trace segment.
  Trace and via copper must stay outside every associated open rectangle.
  The radius participates in the test. A plated via uses a unique slot
  below its net's cap across all layers.
- Each copper record respects the board inset, layer range and its class
  clearance against other nets on that layer. Each trace meets its class
  minimum width. The same board also passes the TPR3 connectivity checks.

Preference is a soft cost. The checker validates the named layer exists.
It makes no claim about optimality, minimum length or preferred-layer use.

### Numeric format

TPI2 starts with board.tpr with its magic changed to TPI2. The remaining
fields are unsigned decimal integers in nm or zero-based indices except
where noted. Whitespace separates fields.

1. Board width, height, placement inset, envelope gap and component count.
2. Per component, x, y, quarter turns (4 to 7 on the back), requested turns
   (8 for free), envelope left, top, right, bottom, goal, two arguments and
   the sides it is on (1 front, 2 back, 3 both). Goals 0 through 8 are
   fixed (x,y), auto, center, left, right, top, bottom, near (anchor,radius)
   and between (anchor,anchor). Anchors index component origins followed
   by physical pad centers in TPA2 order.
3. One component index per pad and one via slot per TPR3 vertex.
4. Bypass count and request count. Each bypass lists two pad indices,
   maximum distance and one-based supply net.
5. Each request lists net, width, via cap, one-based preferred layer and
   rectangle left, top, right, bottom. Four zeros mean no forbidden region.
   Multiple regions repeat the net request.
6. Copper inset, class row count and a minimum width and clearance per net.

### Trust boundary

The proof covers all obligations in the normalized input. Rust still
translates source into that input, resolves wildcard exclusions, computes
envelopes, selects bypass witnesses and identifies capacitor types and
ground connections. Those steps, serialization and KiCad readback are
outside the theorem. Altering or omitting a requirement changes the contract.
Replay regenerates the evidence and checks it byte for byte. Review the
actual KiCad export before fabrication. The additional class check visits
ordered pairs of copper records and can cost quadratic time.
