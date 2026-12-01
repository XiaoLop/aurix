.PHONY: dev package sync-plugins

UV ?= uv

empty :=
space := $(empty) $(empty)
xl-dev := $(LOCALAPPDATA)/XL Tools
xl-dev-cargo := $(xl-dev)/cargo/bin/cargo.exe
LLVM_MINGW ?= $(xl-dev)/toolchains/llvm-mingw
llvm-mingw-bin := $(LLVM_MINGW)/bin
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

# Use the optional LLVM-MinGW compiler for C dependencies without changing Rust's linker.
ifneq ($(wildcard $(subst $(space),\$(space),$(llvm-mingw-bin)/x86_64-w64-mingw32-clang.exe)),)
ifneq ($(wildcard $(subst $(space),\$(space),$(llvm-mingw-bin)/llvm-ar.exe)),)
dev package: export CC_x86_64_pc_windows_gnu ?= $(subst /,\,$(llvm-mingw-bin)/x86_64-w64-mingw32-clang.exe)
dev package: export AR_x86_64_pc_windows_gnu ?= $(subst /,\,$(llvm-mingw-bin)/llvm-ar.exe)
dev package: export WINDRES ?= $(subst /,\,$(llvm-mingw-bin)/x86_64-w64-mingw32-windres.exe)
endif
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

sync-plugins:
	"$(UV)" sync --locked --all-extras

package:
	@cmd /d /c if not exist "$(subst /,\,$(dev-temp))\." mkdir "$(subst /,\,$(dev-temp))"
	"$(UV)" run --no-project --isolated --python 3.12 python scripts/package_windows.py --cargo $(dev-cargo) --uv "$(UV)"
