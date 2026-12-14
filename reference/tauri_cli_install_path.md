# Where shinytauri caches a Tauri CLI

Builds the path from `cache_dir(create = FALSE)`, so it creates nothing.

## Usage

``` r
tauri_cli_install_path(
  version,
  platform = detect_current_platform(),
  arch = detect_current_arch()
)
```

## Arguments

- version:

  Character string. The Tauri CLI version.

- platform:

  Character string. `"mac"`, `"win"` or `"linux"`.

- arch:

  Character string. `"x64"` or `"arm64"`.

## Value

The path `<cache>/tauri-cli/<platform>/<arch>/<version>`.
