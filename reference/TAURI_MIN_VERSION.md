# Lowest Tauri version shinytauri builds with

A `dependencies.tauri.version` below it stops the build with class
`shinytauri_tauri_too_old` (see
[`resolve_tauri_build_version()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/resolve_tauri_build_version.md)).
The wrapper is written and tested for this Tauri release, the pinned
minor version: Tauri 2.12 cannot be built with the pinned tauri-build
and uses webkit2gtk 2 rather than 3. Bump it with
`runtime_versions$tauri` when the wrapper moves to a new minor version.

## Usage

``` r
TAURI_MIN_VERSION
```

## Format

A version string, `"2.13.0"`.
