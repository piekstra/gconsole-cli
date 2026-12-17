BIN := gconsole
CARGO ?= cargo

.PHONY: build release test lint fmt fmt-check clean install deps smoke verify dev

# Every target that produces a binary signs it (cli-common's dev-sign.sh), so
# the code identity stays stable between builds. gconsole reads no keychain
# item itself; Chrome's own cookie key is Chrome's.
build: SIGN_TARGET = target/debug/$(BIN)
build:
	$(CARGO) build
	@$(SIGN)

release: SIGN_TARGET = target/release/$(BIN)
release:
	$(CARGO) build --release
	@$(SIGN)

test:
	node --test tests/setup.test.mjs
	$(CARGO) test

lint:
	$(CARGO) clippy --all-targets -- -D warnings

fmt:
	$(CARGO) fmt

fmt-check:
	$(CARGO) fmt --check

clean:
	$(CARGO) clean

deps:
	$(CARGO) fetch

# `--locked` builds from Cargo.lock, the versions the tests and audit ran on.
install: SIGN_TARGET = $${CARGO_INSTALL_ROOT:-$$HOME/.cargo}/bin/$(BIN)
install:
	$(CARGO) install --path . --locked --force
	@$(SIGN)

dev: SIGN_TARGET = target/debug/$(BIN)
dev:
	$(CARGO) build
	@$(SIGN)

# Offline smoke test: no network and never the real profiles or config. The
# config and data folders live under target/smoke, emptied first, and no
# command here starts Chrome (GCONSOLE_CHROME names no binary).
SMOKE := $(CURDIR)/target/smoke
HERMETIC := HOME=$(SMOKE)/home XDG_DATA_HOME=$(SMOKE)/data XDG_CONFIG_HOME=$(SMOKE)/config \
	GCONSOLE_CHROME=/nonexistent/chrome
SMOKE_COMMANDS := "project create" "api enable" "consent create" "scopes add" "clients create" "auth login" "auth status" "auth logout" "browser start" "browser stop" "browser status" \
	"profiles list" "profiles add" "profiles rename" "profiles remove" "profiles leftovers" "audience show" "audience publish" "audience unpublish" "test-users list" "test-users add" \
	"test-users remove" "scopes list" "branding show" "branding set" "clients list" "clients show" "clients origins add" \
	"clients origins remove" "clients redirects add" "clients redirects remove" "config path" "config show" \
	info completions self-update
smoke: build
	@./target/debug/$(BIN) --version >/dev/null
	@./target/debug/$(BIN) info >/dev/null
	@./target/debug/$(BIN) completions bash >/dev/null
	@mkdir -p $(SMOKE) && find $(SMOKE) -mindepth 1 -delete
	@$(HERMETIC) ./target/debug/$(BIN) auth status --offline --json >/dev/null 2>&1; \
		test $$? -eq 2 || { echo "smoke: a command without --profile is not exit 2"; exit 1; }
	@$(HERMETIC) ./target/debug/$(BIN) profiles add smoke >/dev/null 2>&1
	@$(HERMETIC) ./target/debug/$(BIN) --profile smoke auth status --offline --json >/dev/null
	@$(HERMETIC) ./target/debug/$(BIN) --profile smoke test-users list --project demo-project-1 --json >/dev/null 2>&1; \
		test $$? -eq 3 || { echo "smoke: test-users list without a sign-in is not exit 3"; exit 1; }
	@$(HERMETIC) ./target/debug/$(BIN) --profile smoke audience publish --project demo-project-1 --force --json >/dev/null 2>&1; \
		test $$? -eq 6 || { echo "smoke: publish without --owner-approved is not exit 6"; exit 1; }
	@$(HERMETIC) ./target/debug/$(BIN) --profile smoke branding set --project demo-project-1 --home-page https://app.example.com/ --json >/dev/null 2>&1; \
		test $$? -eq 6 || { echo "smoke: branding set without --force is not exit 6"; exit 1; }
	@for c in $(SMOKE_COMMANDS); do \
		./target/debug/$(BIN) $$c --help >/dev/null || exit 1; done
	@echo "smoke ok"

verify: fmt-check lint test smoke

define SIGN
if [ -x "$$HOME/Dev/cli-common/scripts/dev-sign.sh" ]; then \
	"$$HOME/Dev/cli-common/scripts/dev-sign.sh" "$(SIGN_TARGET)"; \
else echo "cli-common/scripts/dev-sign.sh not found — $(SIGN_TARGET) left ad-hoc signed"; fi
endef
