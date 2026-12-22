# The checker, already built

`copper_check` is the [checker](../compiler/PROOFS.md) for x86-64 Linux, built from
[copper_check/](../copper_check) and [geometry/](../geometry). With it, building PCBL
does not need Rattle or Bazel.

`SHA256SUMS` has the sums of the program and of the sources it was built from.
`make native` stops if any of them has changed.

The proofs were checked when this program was built. To check them yourself, or after
changing the sources, [build Rattle](../README.md#build-the-checker-yourself) and run
`make checker`, which replaces the program and the sums.
