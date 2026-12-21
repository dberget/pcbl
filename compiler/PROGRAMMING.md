# Programming PCBL boards

The compiler evaluates functions, assertions and loops before it resolves
parts and routes. The result is a finite board with ordinary PCBL
declarations. Build and replay use the same compiled Rattle checker as
handwritten boards. No program runs on the PCB.

## Build the filter bank

Run these commands in the unpacked Linux package. In a source checkout,
run `make native` at the repository root, then work from `compiler/` and
use `target/release/pcbl` in place of `./pcbl`.

```sh
./pcbl expand examples/filter-bank.pcbl
./pcbl build examples/filter-bank.pcbl --out bank
./pcbl replay examples/filter-bank.pcbl --out bank
```

Open `bank/board.html`. Select a trace to see its generator line, concrete
declaration and path to a terminal. Open **Compile-time values** to see
the dimensions and electrical calculations. The IR stores exact rational
SI values. The viewer marks decimal approximations with ≈.

Change `channels` in [filter-bank.pcbl](examples/filter-bank.pcbl) and build
into a fresh directory. The board width, all footprints, the net list,
the back-layer return and the peak current change together. The example
models an ideal, unloaded RC network with a 3.3 V input step and initially
discharged capacitors. Its decimal approximation for 2π is 6.283185.
These are design assumptions. No circuit simulation is performed.

## Values and generic functions

```pcbl
fn maximum<T>(a: T, b: T) -> T {
    return if a > b { a } else { b };
}

fn corner(r: Resistance, c: Capacitance) -> Frequency {
    let tau: Time = r * c;
    assert(tau > 0 us, "RC time constant must be positive");
    return 1 / (6.283185 * tau);
}

const track = maximum(250 um, 0.2 mm);
const input = maximum::<Voltage>(3 V, 3300 mV);
const peak: Current = input / 1 kOhm;
const bank: Current = sum i in 0..6 { peak };
assert(bank <= 60 mA, "input budget exceeded");
```

Use immutable `const` and `let` declarations. An optional annotation checks
the inferred type. Names are lexically scoped. Functions see their arguments
and the file's global bindings. Bind globals before evaluating calls that
depend on them. A separate layout inherits the contract's global constants
and cannot replace them. Function declarations are local to their file.

Value functions accept typed parameters, local bindings, assertions and a
final return expression. Calls infer numeric type parameters or accept an
explicit list with `::<...>`. Every occurrence of a type parameter must have
the same type. For example, `maximum(1 V, 1 mA)` fails. Both branches of
a conditional expression must agree in type. Only the selected expression
is evaluated. Logical operators short-circuit. Recursion is bounded.

## Generating physical declarations

```pcbl
fn tap(i: Int, pitch: Length) {
    let x = 3 mm + i * pitch;
    place J[i]: Terminal at ($(x), 2.5 mm);
}

board Header 26 x 10 mm {
    for i in 0..4 {
        emit tap(i, 6 mm);
    }
    net COMMON {
        for i in 0..4 {
            if i > 0 { , }
            J[i].1
        }
    }
    route COMMON 0.4 mm on F.Cu: J0.1 -> J3.1;
}
```

This fragment uses the fab and Terminal definitions from the example.
A function without a return type is a declaration generator. Call it with
`emit`. Use `$(expression)` for a calculated board value and `J[i]` for a
name with a nonnegative integer suffix. Each expansion retains its original
line number. Generated declarations pass through the normal board parser.
A generator called from a layout cannot modify the contract.

Ranges are half-open. A `for` loop can emit declarations, and `sum` adds
a typed expression over the same kind of range. An empty sum has the
quantity type of its body and a value of zero. The compiler checks
expression types in inactive branches. Only emitted PCB syntax goes
through the board grammar. `pcbl expand` prints those declarations
without running geometry checks. With `--layout` it prints the layout.
Builds save expanded inputs as `source.expanded.pcbl` and
`layout.expanded.pcbl` when applicable.

## Types and exact arithmetic

Separate the number and unit with whitespace. Whole numbers are `Int`,
decimal numbers are `Scalar`, and predicates are `Bool`. Division of two
integers returns a rational Scalar. Use `%` for integer remainder.

| Quantity | Units |
| --- | --- |
| Length | mm, um, nm, mil |
| Voltage | kV, V, mV, uV |
| Current | A, mA, uA, nA |
| Resistance | MOhm, kOhm, Ohm, mOhm |
| Power | W, mW, uW |
| Capacitance | F, mF, uF, nF, pF |
| Inductance | H, mH, uH, nH |
| Time | s, ms, us, ns |
| Frequency | GHz, MHz, kHz, Hz |
| Charge | C, mC, uC |
| Energy | J, mJ, uJ |

The compiler normalizes units before comparison or addition. Named products
and inverse quotients include V/A = Ohm, V×A = W, Ohm×F = s, 1/s = Hz,
A×s = C, W×s = J and H/Ohm = s. Unsupported products are errors.
A resistor, capacitor or inductor can take an electrical value in its
placement or use declaration. The quantity must match the part kind.
Quoted component values remain display strings.

Arithmetic uses checked 128-bit fractions. Overflow and division by zero
are errors. Lengths must land on the nanometre grid and rail voltages on
the microvolt grid when used in declarations. Each range permits 10,000
iterations. Per input, evaluation has a 500,000-step budget, a nesting
limit of 32 evaluation frames and an expansion limit of 250,000 tokens
or 8 MiB of token data.

## Proof boundary

The Rust compiler evaluates the program, builds the board and generates
witnesses. Rattle verifies the normalized pin, pad, dimension, clearance
and routing evidence. The evaluator, electrical assertions, source mapping,
model assumptions and KiCad exporter remain outside the formal proofs.
