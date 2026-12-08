.PHONY: build test check clean

export PATH := $(HOME)/.cargo/bin:$(PATH)

ULIMIT = ulimit -v 2343750

build:
	$(ULIMIT) && cargo build

test:
	$(ULIMIT) && cargo test

check:
	$(ULIMIT) && cargo check

clippy:
	$(ULIMIT) && cargo clippy -- -D warnings

clean:
	cargo clean

# Run with the memory limit enforced
run:
	$(ULIMIT) && cargo run -p studio-ui