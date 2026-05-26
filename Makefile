.PHONY: build
build:
	@cargo build --release

.PHONY: run
run:
	@cargo run -- -c data/config.yaml

.PHONY: fmt
fmt:
	@cargo fmt --all

.PHONY: lint
lint:
	@cargo clippy

.PHONY: test
test:
	@cargo test --all
