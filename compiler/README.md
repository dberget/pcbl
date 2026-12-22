# The compiler

The language is described in [LANGUAGE.md](../LANGUAGE.md), its
[functions and units](PROGRAMMING.md) and its [placement and routing](INTENT.md) on
pages of their own.

Write a board in a .pcbl file. Build it, open board.html, and select a trace.
The inspector shows its source, the copper records the compiler emitted
and a checked path to a terminal. Select a step to follow the path. Overview
restores all nets. The layer controls leave through holes visible.

See [Programming PCBL boards](PROGRAMMING.md) for typed electrical
calculations, generic functions, generators and bounded loops.

## Run the Linux package

Keep pcbl and copper_check together. Run these commands from the
directory that contains the two executables.

```sh
./pcbl build examples/blinker.pcbl --out blinker
./pcbl replay examples/blinker.pcbl --out blinker
./pcbl build examples/supplies.contract.pcbl --layout examples/supplies.layout.pcbl --out supplies
```

The compiler requires a fresh output directory. It exits zero only on
success. Replay recompiles the given source and compares all generated
files byte for byte before running the checker again. This is a reproducibility
check. It does not authenticate the source or binaries.

## Build from the repository

On x86-64 Linux, install Rust and Cargo. The checker is already built, in
[prebuilt/](../prebuilt/README.md). Run these commands from the repository root.

```sh
make native
make test
compiler/target/release/pcbl build compiler/examples/blinker.contract.pcbl \
  --layout compiler/examples/blinker.pour.pcbl --out poured
```

The two release binaries implement the entire native build and replay path.
No Python interpreter, Cargo, browser or network is needed to run them.
Open the optional HTML file in a browser. It is self-contained.

## Compilation

1. The Rust parser reads typed declarations, units, net classes, logical
   assignments and physical routes. Lengths use integer nanometres.
2. Elaboration resolves pin aliases, expands blocks, applies placements,
   evaluates supported rules and builds a physical board model.
3. The geometry pass proposes contacts, plated spans and paths. Filled
   layers use rectangular bands around conservative keep-outs.
4. The separate Rattle executable checks the normalized inputs, as
   [PROOFS.md](PROOFS.md) describes. The compiler publishes the preview and
   board only after all required checks succeed.

| File | Purpose |
| --- | --- |
| board.ir.json | Source lines, part origins, nets, integer geometry and witness indices |
| board.plan.json | Solved placement and routing requests when present |
| board.tpp, board.tpa | TPP1 pin ownership and TPA1 pad correspondence |
| board.tpd, board.tpc | TPD1 dimensions and TPC1 copper clearance |
| board.tpr | TPR2 internal and end-to-end connectivity and isolation |
| board.tpi | [TPI1](INTENT.md#verified-layout-acceptance) placement, proximity, class and routing obligations on the same TPR2 records |
| board.kicad_pcb | KiCad layout with the generated geometry |
| board.kicad_pro | KiCad settings: the board's limits and net classes. KiCad rewrites it, so replay does not compare it |
| board-F_Cu.gtl and others | Gerber X2 layers and Excellon drills for a factory |
| board.bom.csv, board.places.csv | Parts and their positions for assembly, from the `buy` lines |
| board.html, board.svg | Interactive inspection and static drawing |
| board.net.json, board.U2.h | Netlist, and the pins of each AVR chip for [firmware](../sim/README.md) |

Feature indices, proof vertices and record indices are distinct, zero-based
namespaces. A root points to itself. Every other feature records the pair
of copper records that witnesses its contact with its parent. For example,
change a via in the source and rebuild to see how the path changes. Remove
the VCC via at 14 mm on Blinker to reproduce an open.

## Proof boundary

Rattle proves properties of the numeric input. The Rust parser, elaboration,
placement and routing search, board-to-record translation, electrical checks, detailed mechanical
rules, fill generation, rendering and KiCad serialization are unverified.
The HTML path shows a proposed tree accepted by the kernel. Replay compares
the export with a regenerated file. It does not independently parse KiCad.
The model assumes nominal solid lands and ideal plating. Narrow necks and
thermal quality in fills require review. Verify the export before fabrication.
