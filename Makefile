.PHONY: dev rebuild package sync-plugins

UV ?= uv

empty :=
space := $(empty) $(empty)
aurix-dev := $(LOCALAPPDATA)/AURIX
legacy-dev := $(LOCALAPPDATA)/XL Tools
ifeq ($(wildcard $(subst $(space),\$(space),$(aurix-dev)/cargo/bin/cargo.exe)),)
ifneq ($(wildcard $(subst $(space),\$(space),$(legacy-dev)/cargo/bin/cargo.exe)),)
aurix-dev := $(legacy-dev)
endif
endif
aurix-dev-cargo := $(aurix-dev)/cargo/bin/cargo.exe
LLVM_MINGW ?= $(aurix-dev)/toolchains/llvm-mingw
llvm-mingw-bin := $(LLVM_MINGW)/bin
dev-cargo := cargo
dev-temp := $(CURDIR)/target/temp

# An isolated user install lets the launcher run from outside a Low Integrity workspace.
ifneq ($(wildcard $(subst $(space),\$(space),$(aurix-dev-cargo))),)
dev-cargo := "$(aurix-dev-cargo)"
dev-temp := $(aurix-dev)/build-temp
dev rebuild package: export CARGO_HOME := $(aurix-dev)/cargo
dev rebuild package: export RUSTUP_HOME := $(aurix-dev)/rustup
dev rebuild package: export CARGO_TARGET_DIR := $(aurix-dev)/dev-target
dev rebuild package: export PATH := $(subst /,\,$(aurix-dev)/cargo/bin);$(subst /,\,$(aurix-dev)/mingw-tools/mingw64/bin);$(PATH)
else ifneq ($(wildcard target/temp/msys-binutils/mingw64/bin/dlltool.exe),)
dev rebuild package: export PATH := $(subst /,\,$(CURDIR)/target/temp/msys-binutils/mingw64/bin);$(PATH)
endif

# Use the optional LLVM-MinGW compiler for C dependencies without changing Rust's linker.
ifneq ($(wildcard $(subst $(space),\$(space),$(llvm-mingw-bin)/x86_64-w64-mingw32-clang.exe)),)
ifneq ($(wildcard $(subst $(space),\$(space),$(llvm-mingw-bin)/llvm-ar.exe)),)
dev rebuild package: export CC_x86_64_pc_windows_gnu ?= $(subst /,\,$(llvm-mingw-bin)/x86_64-w64-mingw32-clang.exe)
dev rebuild package: export AR_x86_64_pc_windows_gnu ?= $(subst /,\,$(llvm-mingw-bin)/llvm-ar.exe)
dev rebuild package: export WINDRES ?= $(subst /,\,$(llvm-mingw-bin)/x86_64-w64-mingw32-windres.exe)
endif
endif

# Keep linker temporary files alongside the chosen build environment.
dev rebuild package: export TMP := $(dev-temp)
dev rebuild package: export TEMP := $(dev-temp)
dev rebuild package: export TMPDIR := $(dev-temp)
dev-data := $(CURDIR)/.aurix
ifeq ($(wildcard .aurix/aurix.db),)
ifneq ($(wildcard .xl-tools/xl-tools.db),)
dev-data := $(CURDIR)/.xl-tools
endif
endif
dev rebuild: export AURIX_DATA_DIR ?= $(if $(XL_TOOLS_DATA_DIR),$(XL_TOOLS_DATA_DIR),$(dev-data))
dev rebuild:
	@cmd /d /c if not exist "$(subst /,\,$(dev-temp))\." mkdir "$(subst /,\,$(dev-temp))"
	$(if $(filter rebuild,$@),$(dev-cargo) clean --locked -p aurix -p aurix-plugin-sdk --profile dev)
	$(dev-cargo) run --locked --bin aurix

sync-plugins:
	"$(UV)" sync --locked --all-extras

package:
	@cmd /d /c if not exist "$(subst /,\,$(dev-temp))\." mkdir "$(subst /,\,$(dev-temp))"
	"$(UV)" run --no-project --isolated --with packaging==25.0 --python 3.12 python scripts/package_windows.py --cargo $(dev-cargo) $(if $(filter 1,$(KEEP_OCR_DEBUG)),--keep-ocr-debug)
