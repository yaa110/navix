.PHONY: build
build:
	@cargo build --release

.PHONY: run
run:
	@cargo run --release -- -c data/config.yaml

.PHONY: install
install:
	@bash scripts/install.sh

.PHONY: uninstall
uninstall:
	@bash scripts/install.sh --uninstall

.PHONY: fmt
fmt:
	@rustup component add rustfmt --toolchain nightly > /dev/null 2>&1 || rustup toolchain install nightly --component rustfmt
	@cargo +nightly fmt --all

.PHONY: lint
lint:
	@cargo clippy

.PHONY: test
test:
	@cargo test --all
