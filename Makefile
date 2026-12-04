# Makefile - convenience targets for fuse-rs
#
# 20261204 - Created by Claude (claude.ai, Anthropic) - scottfk

REFERENCE ?= ../fuse

.PHONY: all reference check clippy fmt clean

all:
	cargo build --release

reference:
	tools/build-reference.sh $(REFERENCE)

check:
	@test -x $(REFERENCE)/build/util/fusermount3 || tools/build-reference.sh $(REFERENCE)
	FUSE_REFERENCE=$(abspath $(REFERENCE)) cargo test --release

clippy:
	cargo clippy --all-targets -- -D warnings

fmt:
	cargo fmt

clean:
	cargo clean
