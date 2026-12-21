.PHONY: install
install:
	cargo build --release
	cp target/release/crop $(HOME)/toolkit/crop
