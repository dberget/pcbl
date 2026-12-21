# SPDX-License-Identifier: Apache-2.0
CARGO ?= $(if $(wildcard $(HOME)/.cargo/bin/cargo),$(HOME)/.cargo/bin/cargo,cargo)
.PHONY: native sim wasm test example
native:
	bazel build //copper_check
	$(CARGO) build --locked --release --manifest-path compiler/Cargo.toml
	install -m755 bazel-bin/copper_check/copper_check compiler/target/release/copper_check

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
