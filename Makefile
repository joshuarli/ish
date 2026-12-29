NAME       := ish
TEST_BINARY_ENV := ISH_TEST_BINARY
TEST_TARGETS := --lib --tests
HOST       := $(shell rustc -vV | awk '/^host:/ {print $$2}')
TARGET     ?= $(subst -unknown-linux-gnu,-unknown-linux-musl,$(HOST))
TARGET_ENV := $(shell printf '%s' "$(TARGET)" | tr '[:lower:]-' '[:upper:]_')
CARGO_CMD  := $(if $(findstring -linux-musl,$(TARGET)),$(shell command -v musl-cargo 2>/dev/null || printf cargo),cargo)
cargo = $(if $(findstring -linux-musl,$(TARGET)),,$(if $(filter release-static test,$(1)),CARGO_TARGET_$(TARGET_ENV)_LINKER=clang ,)$(if $(filter release-static,$(1)),RUSTFLAGS="-Cpanic=abort")) MUSL_TARGET="$(TARGET)" MUSL_BUILD_MODE="$(1)" $(CARGO_CMD)

RUSTYBENCH_DEFAULT := $(CURDIR)/.work/tools/bin/rustybench
RUSTYBENCH ?= "$(RUSTYBENCH_DEFAULT)"
KACHE_BIN_DIR ?= $(patsubst %/,%,$(dir $(shell command -v kache)))
KACHE_CACHE_DIR ?=
KACHE_DOCKER_ARGS := $(if $(KACHE_BIN_DIR),-v "$(KACHE_BIN_DIR)/kache:/usr/local/bin/kache:ro" -v "$(KACHE_BIN_DIR)/kache-engine:/usr/local/bin/kache-engine:ro" -e RUSTC_WRAPPER=kache) $(if $(KACHE_CACHE_DIR),-v "$(KACHE_CACHE_DIR):/kache" -e KACHE_CACHE_DIR=/kache --tmpfs /kache-runtime -e KACHE_RUNTIME_DIR=/kache-runtime)

.PHONY: build test test-epsh conformance verify verify-mutations verify-refinement check test-ci release verify-release bench bench-fs bench-syscalls rustybench install install-login-shell lint fix test-release release-portable verify-release-portable test-release-portable

build:
	$(call cargo,dev) build

test:
	$(call cargo,test) test --quiet

test-epsh:
	@mkdir -p .work/tmp
	TMPDIR="$(CURDIR)/.work/tmp" cargo test -p epsh --lib --tests

bench-fs:
	@test -n "$(FS_BENCH_ROOT)" -a -n "$(FS_BENCH_IDENTITY)" || { echo 'set FS_BENCH_ROOT and FS_BENCH_IDENTITY from benches/fs/bench.sh prepare' >&2; exit 2; }
	benches/fs/bench.sh measure "$(FS_BENCH_ROOT)" "$(FS_BENCH_IDENTITY)" "$(or $(FS_BENCH_WORKLOAD),all)" $(if $(FS_BENCH_CROSS_ROOT),"$(FS_BENCH_CROSS_ROOT)" "$(FS_BENCH_CROSS_IDENTITY)")

conformance:
	@mkdir -p .work/tmp
	TMPDIR="$(CURDIR)/.work/tmp" cargo test -p epsh --test conformance -- --nocapture

verify:
	@git check-ignore -q .work/ || printf '\n.work/\n' >> "$$(git rev-parse --git-path info/exclude)"
	@mkdir -p .work/tmp
	cd formal && TMPDIR="$(CURDIR)/.work/tmp" lake build semanticBridge protocolTests IshSemantics.Audit
	cd formal && TMPDIR="$(CURDIR)/.work/tmp" lake exe protocolTests
	cd formal && TMPDIR="$(CURDIR)/.work/tmp" lake env lean IshSemantics/Audit.lean
	TMPDIR="$(CURDIR)/.work/tmp" cargo run --quiet -p ish --example semantic_bridge -- --cases 1000
	$(MAKE) verify-mutations

verify-mutations:
	python3 -B scripts/test-semantic-mutations.py
	python3 scripts/check-semantic-mutations.py

verify-refinement:
	python3 scripts/check-refinement.py

check:
	@mkdir -p .work/tmp
	TMPDIR="$(CURDIR)/.work/tmp" CARGO_BUILD_WARNINGS=deny cargo check --workspace --all-targets
	TMPDIR="$(CURDIR)/.work/tmp" cargo test --workspace --lib --tests
	$(MAKE) verify

test-release:
	@test -x "target/$(TARGET)/dist/$(NAME)"
	$(TEST_BINARY_ENV)="$(CURDIR)/target/$(TARGET)/dist/$(NAME)" \
	$(call cargo,test) test --quiet --release $(TEST_TARGETS)

# CI's Linux jobs: lint and test inside the locally built ish-builder image.
test-ci:
	docker run --rm --init --platform "$(PLATFORM)" $(KACHE_DOCKER_ARGS) -e CI -v "$(CURDIR):/ish" -w /ish ish-builder:$(TARGET) \
	  sh -ec 'MUSL_TARGET=$(TARGET) MUSL_BUILD_MODE=test musl-cargo check --workspace --all-targets && make test TARGET=$(TARGET)'

release:
	$(call cargo,release-static) clean -p $(NAME) --profile dist --target $(TARGET)
	$(call cargo,release-static) build --profile dist -p $(NAME) \
	  -Z build-std=std \
	  -Z build-std-features= \
	  --target $(TARGET)

release-portable:
	@test "$(TARGET)" = "x86_64-unknown-linux-musl" || { echo 'release-portable: TARGET must be x86_64-unknown-linux-musl' >&2; exit 2; }
	$(call cargo,release-portable) clean -p $(NAME) --profile dist --target $(TARGET)
	$(call cargo,release-portable) build --profile dist -p $(NAME) \
	  -Z build-std=std \
	  -Z build-std-features= \
	  --target $(TARGET)
	mkdir -p "target/$(TARGET)/dist-portable"
	cp "target/$(TARGET)/dist/$(NAME)" "target/$(TARGET)/dist-portable/$(NAME)"

verify-release-portable:
	@test "$(TARGET)" = "x86_64-unknown-linux-musl" || { echo 'verify-release-portable: TARGET must be x86_64-unknown-linux-musl' >&2; exit 2; }
	@test -f "target/$(TARGET)/dist-portable/$(NAME)"
	@command -v readelf >/dev/null || { echo 'readelf is required for release verification'; exit 1; }
	@command -v objdump >/dev/null || { echo 'objdump is required for portable release verification'; exit 1; }
	@file "target/$(TARGET)/dist-portable/$(NAME)" | grep -Eq 'static-pie linked|statically linked' || { echo 'portable release is not statically linked'; exit 1; }
	@file "target/$(TARGET)/dist-portable/$(NAME)" | grep -q 'stripped' || { echo 'portable release is not stripped'; exit 1; }
	@! readelf -l "target/$(TARGET)/dist-portable/$(NAME)" | grep -q INTERP || { echo 'portable release has a dynamic ELF interpreter'; exit 1; }
	@! readelf -d "target/$(TARGET)/dist-portable/$(NAME)" | grep -q NEEDED || { echo 'portable release has dynamic dependencies'; exit 1; }
	@! objdump -d "target/$(TARGET)/dist-portable/$(NAME)" | grep -qEw 'popcnt|lzcnt|tzcnt|pcmpestri|pcmpistri|crc32|movbe|aesenc|aesdec|pclmulqdq|bzhi|pdep|pext|mulx|adox|adcx|andn|rorx|sha1rnds4|sha256rnds2|vzeroupper|vzeroall' || { echo 'portable release uses instructions beyond baseline x86-64'; exit 1; }

test-release-portable:
	@test "$(TARGET)" = "x86_64-unknown-linux-musl" || { echo 'test-release-portable: TARGET must be x86_64-unknown-linux-musl' >&2; exit 2; }
	@test -x "target/$(TARGET)/dist-portable/$(NAME)"
	$(TEST_BINARY_ENV)="$(CURDIR)/target/$(TARGET)/dist-portable/$(NAME)" \
	$(call cargo,test) test --quiet --release $(TEST_TARGETS)

verify-release:
	@test -f "target/$(TARGET)/dist/$(NAME)"
	@if echo "$(TARGET)" | grep -q -- '-linux-musl$$'; then \
		command -v readelf >/dev/null || { echo 'readelf is required for release verification'; exit 1; }; \
		file "target/$(TARGET)/dist/$(NAME)" | grep -Eq 'static-pie linked|statically linked' || { echo 'release is not statically linked'; exit 1; }; \
		file "target/$(TARGET)/dist/$(NAME)" | grep -q 'stripped' || { echo 'release is not stripped'; exit 1; }; \
		! readelf -l "target/$(TARGET)/dist/$(NAME)" | grep -q INTERP || { echo 'release has a dynamic ELF interpreter'; exit 1; }; \
		! readelf -d "target/$(TARGET)/dist/$(NAME)" | grep -q NEEDED || { echo 'release has dynamic dependencies'; exit 1; }; \
	else \
		echo "Skipping ELF checks for $(TARGET)"; \
	fi

lint:
	CARGO_BUILD_WARNINGS=deny cargo check --workspace --all-targets
	uvx ruff@0.17.3 check scripts

ifeq ($(RUSTYBENCH),"$(RUSTYBENCH_DEFAULT)")
bench bench-syscalls: rustybench
endif

rustybench:
	@mkdir -p "$(CURDIR)/.work/tmp" "$(CURDIR)/.work/tools"
	@if test ! -x "$(RUSTYBENCH_DEFAULT)"; then TMPDIR="$(CURDIR)/.work/tmp" cargo install rustybench --version 0.3.0 --locked --root "$(CURDIR)/.work/tools"; fi

bench:
	@$(RUSTYBENCH) baseline --root "$(CURDIR)" --baseline "$(CURDIR)/benches/baseline.json" -- cargo bench --bench bench

bench-syscalls:
	@$(RUSTYBENCH) syscalls --root "$(CURDIR)"

install: release
	@set -eu; \
	  install_dir="$(HOME)/.local/bin"; \
	  mkdir -p "$$install_dir"; \
	  install -m 755 "target/$(TARGET)/dist/$(NAME)" "$$install_dir/$(NAME)"; \
	  if test "$$(uname -s)" = Darwin; then codesign -fs - "$$install_dir/$(NAME)"; fi

# Registers the installed binary in /etc/shells and makes it the login shell.
# Separate from install because it needs privilege and changes account state.
install-login-shell: install
	@set -eu; \
	  install_dir="$(HOME)/.local/bin"; \
	  shell_path="$$(cd "$$install_dir" && pwd -P)/$(NAME)"; \
	  login_user="$$(id -un)"; \
	  test -f /etc/shells || { echo '/etc/shells is required to register ish as a login shell' >&2; exit 1; }; \
	  command -v chsh >/dev/null 2>&1 || { echo 'chsh is required to set the login shell' >&2; exit 1; }; \
	  if test "$$(uname -s)" = Darwin; then \
	    current_shell="$$(id -P "$$login_user" | awk -F: 'NF >= 8 { print $$8; exit }')"; \
	  elif command -v getent >/dev/null 2>&1; then \
	    current_shell="$$(getent passwd "$$login_user" | awk -F: -v user="$$login_user" '$$1 == user { print $$7; exit }')"; \
	  else \
	    current_shell="$$(awk -F: -v user="$$login_user" '$$1 == user { print $$7; exit }' /etc/passwd)"; \
	  fi; \
	  test -n "$$current_shell" || { echo "could not determine the current shell for $$login_user" >&2; exit 1; }; \
	  needs_setup=0; \
	  if ! grep -Fqx -- "$$shell_path" /etc/shells || test "$$current_shell" != "$$shell_path"; then needs_setup=1; fi; \
	  privilege=; \
	  if test "$$needs_setup" -eq 1 && test "$$(id -u)" -ne 0; then \
	    if command -v sudo >/dev/null 2>&1; then privilege=sudo; \
	    elif command -v doas >/dev/null 2>&1; then privilege=doas; \
	    else echo 'sudo or doas is required to register ish as a login shell' >&2; exit 1; fi; \
	  fi; \
	  if test "$$needs_setup" -eq 1; then \
	    run_privileged() { if test -n "$$privilege"; then "$$privilege" "$$@"; else "$$@"; fi; }; \
	    run_privileged sh -c 'set -eu; \
	      shell_path=$$1; login_user=$$2; current_shell=$$3; \
	      if ! grep -Fqx -- "$$shell_path" /etc/shells; then printf "%s\n" "$$shell_path" >> /etc/shells; fi; \
	      if test "$$current_shell" != "$$shell_path"; then chsh -s "$$shell_path" "$$login_user"; fi' \
	      ish "$$shell_path" "$$login_user" "$$current_shell"; \
	  fi

.PHONY: clean
clean:
	@if test -L ./target || { test -e ./target && ! test -d ./target; }; then \
	  printf '%s\n' 'make clean: ./target must be a local build directory' >&2; exit 1; \
	fi
	rm -rf -- ./target
