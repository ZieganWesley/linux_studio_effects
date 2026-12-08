.PHONY: build test check clippy fmt clean run package

export PATH := $(HOME)/.cargo/bin:$(PATH)

ULIMIT = ulimit -v 2343750

build:
	$(ULIMIT) && cargo build --workspace

test:
	$(ULIMIT) && cargo test --workspace

check:
	$(ULIMIT) && cargo check --workspace

clippy:
	$(ULIMIT) && cargo clippy --workspace --all-targets -- -D warnings

fmt:
	$(ULIMIT) && cargo fmt --check

clean:
	cargo clean

# Run with the memory limit enforced
run:
	$(ULIMIT) && cargo run -p studio-ui

# Build a release binary for packaging
package:
	$(ULIMIT) && cargo build --release -p studio-ui
	@echo "Release binary: target/release/studio-effects"