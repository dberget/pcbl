# Conformance tests

Board files with their expected results, and a program that runs them. It only uses
the compiler's command line, so it works with any version.

```sh
cd conformance && cargo build --release
R="target/release/conformance --compiler ../compiler/target/release/pcbl"
$R                                  # all cases, a second or two
$R --kicad /usr/bin/kicad-cli       # with KiCad as a second judge
$R --only copper/via                # some of them
$R fuzz garbage --seconds 60        # broken files, which must not cause a crash
$R fuzz math                        # exact arithmetic, true and false claims
$R fuzz solve --kicad kicad-cli     # random boards for the placer and router
$R fuzz dense --count 40            # chips with little room between them, for the router
$R fuzz duel --opponent ./old.sh    # nudged numbers, against another compiler
```

It needs only Rust. Failures of the random tests are saved as `found-*.pcbl`, with
the seed that makes them again.

## A case

```pcbl
// expect: fail ring | TPD1
// check: distance C1 U1.8 <= 3
// same as: unrolled.pcbl
...
// --- layout ---
...
```

`expect: fail` lists texts of which one has to be in the message. Another
message is reported, but does not count as a failure. `also` names a second
mistake that has to be told at once. `check` measures the finished KiCad file. `same as` compares its copper with another case.

Every case that passes is also built with other spacing and comments, built from
its own `expand` output, and replayed. All of these have to give the same copper.
A design that is refused must not leave a KiCad file behind.

| Folder | What it covers |
|---|---|
| `copper/` | Every limit, exactly at it and 1 nm past it |
| `refuse/` | Mistakes in wiring, voltages, blocks, rules and syntax |
| `boards/` | Whole boards |
| `program/` | Functions, loops, units and exact arithmetic |
| `solver/` | Placement and routing by intent |
| `later/` | For language that is documented but not there yet. Being refused is fine in this folder, passing wrongly is not. Empty at the moment. |

The Python version agreed with every case that it can read until 2026-12-21. The cases
about shared supplies, small vias in pours and rules that stop early are newer.
