.PHONY: dev

# Keep linker temporary files in the workspace.
dev: export TMP := $(CURDIR)/target/temp
dev: export TEMP := $(CURDIR)/target/temp
dev: export TMPDIR := $(CURDIR)/target/temp
dev: export XL_TOOLS_DATA_DIR ?= $(CURDIR)/.xl-tools
dev:
	@cmd /d /c if not exist "target\temp\." mkdir "target\temp"
	cargo clean --locked -p xl-tools --profile dev
	cargo run --locked --bin xl-tools
