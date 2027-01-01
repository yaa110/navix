.PHONY: build
build:
	@cargo build --release
	@if [ "$$(uname -s)" = "Darwin" ] && [ -f assets/navix.entitlements ]; then \
		codesign --force --sign - --entitlements assets/navix.entitlements target/release/navix; \
	fi

.PHONY: run
run: build
	@./target/release/navix -c data/config.yaml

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
