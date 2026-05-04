.PHONY: build
build:
	@cargo build --release

.PHONY: run
run:
	@cargo run -- -c data/config.yaml

.PHONY: fmt
fmt:
	@cargo fmt

.PHONY: lint
lint:
	@cargo clippy
