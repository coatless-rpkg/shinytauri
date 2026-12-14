# Write the app's Cargo.toml

Renders `inst/tauri/Cargo.toml.whisker` into `src-tauri/Cargo.toml`, the
same way the repository's `inst/tauri/wrapper/Cargo.toml` is rendered,
so that for the pinned Tauri the two files are equal. The pinned Tauri
gets the pinned `tauri-build` and a copy of the wrapper's `Cargo.lock`,
so cargo can build with `--locked`. A later Tauri 2 release gets any
`tauri-build` 2 and no lock, since the pinned lock does not fit it.

## Usage

``` r
write_cargo_toml(output_dir, tauri_version)
```

## Arguments

- output_dir:

  Character. The generated Tauri project directory.

- tauri_version:

  Character. The Tauri version, from
  [`resolve_tauri_build_version()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/resolve_tauri_build_version.md).

## Value

`TRUE` when it copied `Cargo.lock`, otherwise `FALSE`.
