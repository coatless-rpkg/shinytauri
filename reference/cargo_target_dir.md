# Where cargo builds the apps for one Tauri version and target

Apps built with the same Tauri version and target share this directory,
so Tauri's dependencies compile once rather than once per app. Builds
the path and creates nothing. The last folder is named `target`, as the
wrapper needs: only a binary run from a cargo output folder takes its
resources from `SHINYTAURI_RESOURCES`, which is how
[`run_tauri_app()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/run_tauri_app.md)
runs an app without bundling it.

## Usage

``` r
cargo_target_dir(tauri_version, triple)
```

## Arguments

- tauri_version:

  Character string. The Tauri version, such as `"2.13.0"`.

- triple:

  Character string. The Rust target triple, such as
  `"aarch64-apple-darwin"`.

## Value

The path `<cache>/cargo-target/<tauri_version>/<triple>/target`, whose
parent, the `<triple>` folder,
[`cache_remove()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/cache_remove.md)
deletes. On Windows,
`%LOCALAPPDATA%/shinytauri/ct/<tauri_version>/target`, where
[`cache_remove()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/cache_remove.md)
deletes `target/<triple>`.

## Details

On Windows the folder is outside the cache, in
[`windows_target_root()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/windows_target_root.md),
and has no `<triple>` level: cargo already keeps each target's output in
`target/<triple>`. The build's paths are then far shorter, which matters
when Windows' long paths are off and every path must stay under 260
characters.
