# validate_rust_toolchain explains how to fix each problem

    Code
      validate_rust_toolchain()
    Condition
      Error in `validate_rust_toolchain()`:
      ! Rust is required but not found
      i Install it, without admin rights, with: `shinytauri::install_rust()`
      i Or install rustup from <https://rustup.rs/>

---

    Code
      validate_rust_toolchain(config = list(rust = list(version = "1.95.0")))
    Condition
      Error in `validate_rust_toolchain()`:
      ! Rust toolchain "1.95.0", set by rust.version, is not installed
      i Install it with: `shinytauri::install_rust(version = "1.95.0")`

---

    Code
      validate_rust_toolchain()
    Condition
      Error in `validate_rust_toolchain()`:
      ! Rust 1.90.0 is too old; 1.94.0 or newer is required
      i Install a current version with: `shinytauri::install_rust()`
      i Or update it with: `rustup update`

---

    Code
      validate_rust_toolchain(c("aarch64-apple-darwin", "x86_64-apple-darwin"))
    Condition
      Error in `validate_rust_toolchain()`:
      ! The Rust target "x86_64-apple-darwin" is not installed
      i Add it with: `shinytauri::install_rust(arch = "x64")`

---

    Code
      validate_rust_toolchain("x86_64-apple-darwin")
    Condition
      Error in `validate_rust_toolchain()`:
      ! The Rust target "x86_64-apple-darwin" is not installed
      i Add it with: `rustup target add x86_64-apple-darwin --toolchain stable-aarch64-apple-darwin`

---

    Code
      validate_rust_toolchain("x86_64-apple-darwin")
    Condition
      Error in `validate_rust_toolchain()`:
      ! The Rust target "x86_64-apple-darwin" is not installed
      i This Rust has no rustup, so it cannot add targets; `shinytauri::install_rust()` installs one that can

---

    Code
      validate_rust_toolchain()
    Condition
      Error in `validate_rust_toolchain()`:
      ! rustup's default toolchain "stable-aarch64-apple-darwin" is not installed
      i Install the pinned toolchain with: `shinytauri::install_rust()`

# validate_tauri_cli accepts a Tauri 2 CLI and names the fix otherwise

    Code
      validate_tauri_cli()
    Condition
      Error in `validate_tauri_cli()`:
      ! Tauri CLI 1.6.3 at '/fake/cargo-tauri' is not a Tauri 2 CLI
      i Install the Tauri 2 CLI with: `shinytauri::install_tauri_cli()`

# validate_platform_build_tools checks this platform's tools

    Code
      validate_platform_build_tools("linux")
    Condition
      Error in `validate_platform_build_tools()`:
      ! Building on Linux needs packages that are missing: WebKitGTK 4.1 and librsvg
      i Install them with: `sudo apt install libwebkit2gtk-4.1-dev librsvg2-dev`

# validate_rust_toolchain names the fix for the problems the other snapshots skip

    Code
      validate_rust_toolchain()
    Condition
      Error in `validate_rust_toolchain()`:
      ! rustup has no default Rust toolchain
      i Install the pinned toolchain with: `shinytauri::install_rust()`

---

    Code
      validate_rust_toolchain(config = list(rust = list(version = "1.100.1")))
    Condition
      Error in `validate_rust_toolchain()`:
      ! Rust was found in '/fake/bin', but `rustc --version` failed
      i Install a working copy with: `shinytauri::install_rust(version = "1.100.1")`

---

    Code
      validate_rust_toolchain(c("aarch64-apple-darwin", "x86_64-apple-darwin"))
    Condition
      Error in `validate_rust_toolchain()`:
      ! The Rust targets "aarch64-apple-darwin" and "x86_64-apple-darwin" are not installed
      i Add them with: `shinytauri::install_rust(arch = c("arm64", "x64"))`

---

    Code
      validate_rust_toolchain(config = list(rust = list(version = "1.99.0")))
    Condition
      Error in `validate_rust_toolchain()`:
      ! rust.version asks for Rust 1.99.0, but the Rust on PATH is 1.100.1
      i Install Rust 1.99.0 with: `shinytauri::install_rust(version = "1.99.0")`

---

    Code
      validate_rust_toolchain("x86_64-apple-darwin", config = list(rust = list(
        version = "1.100.1")))
    Condition
      Error in `validate_rust_toolchain()`:
      ! The Rust target "x86_64-apple-darwin" is not installed
      i This Rust has no rustup, so it cannot add targets; `shinytauri::install_rust(version = "1.100.1")` installs one that can

---

    Code
      validate_rust_toolchain()
    Condition
      Error in `validate_rust_toolchain()`:
      ! Rust 1.90.0 is too old; 1.94.0 or newer is required
      i Install a current version with: `shinytauri::install_rust()`
      i Or update the Rust your system package manager installed

# validate_tauri_cli names the fix for a missing or silent CLI

    Code
      validate_tauri_cli()
    Condition
      Error in `validate_tauri_cli()`:
      ! The Tauri CLI is not installed
      i `export()` installs it when it builds, or install it now with: `shinytauri::install_tauri_cli()`

---

    Code
      validate_tauri_cli()
    Condition
      Error in `validate_tauri_cli()`:
      ! The Tauri CLI at '/fake/cargo-tauri' did not report its version
      i Reinstall it with: `shinytauri::install_tauri_cli(force = TRUE)`

# validate_platform_build_tools names the fix on each platform

    Code
      validate_platform_build_tools("mac")
    Condition
      Error in `validate_platform_build_tools()`:
      ! Xcode Command Line Tools are required but not found
      i Install them with: `xcode-select --install`

---

    Code
      validate_platform_build_tools("win")
    Condition
      Error in `validate_platform_build_tools()`:
      ! The Microsoft C++ Build Tools are required but not found
      i Install the Desktop development with C++ workload from <https://visualstudio.microsoft.com/visual-cpp-build-tools/>

---

    Code
      validate_platform_build_tools("linux")
    Condition
      Error in `validate_platform_build_tools()`:
      ! Building on Linux needs packages that are missing: WebKitGTK 4.1
      i Install the packages that provide: webkit2gtk-4.1 >= 2.40

# Windows ARM64 needs clang

    Code
      validate_platform_build_tools("win", arch = "arm64")
    Condition
      Error in `validate_platform_build_tools()`:
      ! clang is required to build for Windows on ARM64 but was not found
      i Add Visual Studio's 'VC\Tools\Llvm\x64\bin' (or 'ARM64\bin') folder to PATH, or install LLVM with its add-to-PATH option.

