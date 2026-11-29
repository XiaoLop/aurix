.PHONY: dev package

UV ?= uv

empty :=
space := $(empty) $(empty)
xl-dev := $(LOCALAPPDATA)/XL Tools
xl-dev-cargo := $(xl-dev)/cargo/bin/cargo.exe
dev-cargo := cargo
dev-temp := $(CURDIR)/target/temp

# An isolated user install lets the launcher run from outside a Low Integrity workspace.
ifneq ($(wildcard $(subst $(space),\$(space),$(xl-dev-cargo))),)
dev-cargo := "$(xl-dev-cargo)"
dev-temp := $(xl-dev)/build-temp
dev package: export CARGO_HOME := $(xl-dev)/cargo
dev package: export RUSTUP_HOME := $(xl-dev)/rustup
dev package: export CARGO_TARGET_DIR := $(xl-dev)/dev-target
dev package: export PATH := $(subst /,\,$(xl-dev)/cargo/bin);$(subst /,\,$(xl-dev)/mingw-tools/mingw64/bin);$(PATH)
else ifneq ($(wildcard target/temp/msys-binutils/mingw64/bin/dlltool.exe),)
dev package: export PATH := $(subst /,\,$(CURDIR)/target/temp/msys-binutils/mingw64/bin);$(PATH)
endif

# Keep linker temporary files alongside the chosen build environment.
dev package: export TMP := $(dev-temp)
dev package: export TEMP := $(dev-temp)
dev package: export TMPDIR := $(dev-temp)
dev: export XL_TOOLS_DATA_DIR ?= $(CURDIR)/.xl-tools
dev:
	@cmd /d /c if not exist "$(subst /,\,$(dev-temp))\." mkdir "$(subst /,\,$(dev-temp))"
	$(dev-cargo) clean --locked -p xl-tools --profile dev
	$(dev-cargo) run --locked --bin xl-tools

package:
	@cmd /d /c if not exist "$(subst /,\,$(dev-temp))\." mkdir "$(subst /,\,$(dev-temp))"
	"$(UV)" run --no-project --isolated --python 3.12 python scripts/package_windows.py --cargo $(dev-cargo) --uv "$(UV)"
