# SPDX-License-Identifier: Apache-2.0
CARGO ?= $(if $(wildcard $(HOME)/.cargo/bin/cargo),$(HOME)/.cargo/bin/cargo,cargo)
.PHONY: native checker sim wasm test example
native:
	@sha256sum --check --quiet prebuilt/SHA256SUMS || { echo "The checker in prebuilt/ does not match its sources. Run make checker, which needs Rattle."; exit 1; }
	$(CARGO) build --locked --release --manifest-path compiler/Cargo.toml
	install -m755 prebuilt/copper_check compiler/target/release/copper_check

# Checks the proofs and builds the checker again. Only this needs Rattle and Bazel.
checker:
	bazel build //copper_check
	install -m755 bazel-bin/copper_check/copper_check prebuilt/copper_check
	find prebuilt/copper_check copper_check geometry -type f | LC_ALL=C sort | xargs sha256sum > prebuilt/SHA256SUMS

sim:
	$(CARGO) build --locked --release --manifest-path sim/Cargo.toml

# The simulator for browsers, without the paths of this computer in it.
wasm:
	RUSTFLAGS="--remap-path-prefix=$(HOME)=/home" $(CARGO) build --locked --release --lib --target wasm32-unknown-unknown --manifest-path sim/Cargo.toml

test: native
	$(CARGO) test --locked --release --manifest-path compiler/Cargo.toml
	$(CARGO) test --locked --release --manifest-path sim/Cargo.toml

example: native
	compiler/target/release/pcbl build compiler/examples/blinker.pcbl --out blinker-native
