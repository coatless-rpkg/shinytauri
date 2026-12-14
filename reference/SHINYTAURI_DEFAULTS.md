# Default configuration values for shinytauri

A list containing all default values used when no configuration file
exists or when specific values are not provided.

## Usage

``` r
SHINYTAURI_DEFAULTS
```

## Format

A named list with the following elements:

- window_width:

  Default window width in pixels (1200)

- window_height:

  Default window height in pixels (800)

- server_port:

  Default local server port (3838)

- app_version:

  Default application version ("1.0.0")

- valid_app_types:

  Valid application types

- valid_platforms:

  Valid target platforms

- valid_architectures:

  Valid CPU architectures

- valid_runtime_strategies:

  Valid runtime strategies

- valid_container_engines:

  Valid container engines

- splash:

  Default splash screen settings

- tray:

  Default system tray settings

- menu:

  Default application menu settings

- updates:

  Default auto-update settings

- preloader:

  Default preloader settings

- container:

  Default container strategy settings

- dependencies:

  Default dependency detection and runtime settings

- logging:

  Default logging settings

- signing:

  Default code-signing settings

- lifecycle:

  Default lifecycle and prompt settings

- installer:

  Default installer branding settings; `webview2` (`"download"`) is how
  the Windows installer gets WebView2, one of the names of
  [WEBVIEW2_INSTALL_MODES](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/WEBVIEW2_INSTALL_MODES.md)

- runtime_versions:

  Maintained "latest known" runtime version pins: `r`, `python`
  (`version` and `release`), `tauri`, and `rust` (the toolchain
  [`install_rust()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/install_rust.md)
  installs)

- tauri_toolchain:

  Pinned toolchain installers, not settable from config: `cli` (Tauri
  CLI version), `build` (tauri-build crate version, required exactly
  when the app uses the pinned Tauri), `rustup` (rustup-init version),
  and `cli_sha256` (named character vector, host triple to the SHA-256
  of that host's prebuilt Tauri CLI archive)

- dependencies\$tauri:

  Default Tauri dependency settings; `version` is NULL (use pin) or a
  version string

- dependencies\$system_packages:

  Default system package list (NULL)
