# Build a Tauri project's bundles for one target and copy them

Runs `cargo-tauri build` for `triple` in the target folder that
[`cargo_target_dir()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/cargo_target_dir.md)
gives, then copies the bundles it wrote into `dest`. That folder is
shared by every app built with the same Tauri version for the same
target, so the bundle folder is deleted first: the bundles of the app
built before this one must not reach `dest`. A `.app` folder is copied
whole. An update file gets its name in `update_files` and its signature
beside it
([`copy_update_file()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/copy_update_file.md)).

## Usage

``` r
tauri_build_bundles(
  output_dir,
  cli,
  triple,
  tauri_version,
  bundles,
  locked,
  rust,
  dest,
  env = NULL,
  update_files = NULL,
  verbose = TRUE
)
```

## Arguments

- output_dir:

  Character. The generated Tauri project directory.

- cli:

  Character. Path to `cargo-tauri`, from
  [`ensure_tauri_cli()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/ensure_tauri_cli.md).

- triple:

  Character. The Rust target, such as `"aarch64-apple-darwin"`.

- tauri_version:

  Character. The Tauri version, from
  [`resolve_tauri_build_version()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/resolve_tauri_build_version.md).

- bundles:

  Character vector. The bundles to build, from
  [`build_bundles()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/build_bundles.md).

- locked:

  Logical. Whether cargo builds with `--locked`, as when
  [`write_cargo_toml()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/write_cargo_toml.md)
  copied the lock.

- rust:

  List. The toolchain from
  [`rust_toolchain()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/rust_toolchain.md).

- dest:

  Character. The folder to copy the bundles into. It is created when
  missing.

- env:

  Named character vector of values for the CLI's environment, such as
  the signing credentials from
  [`open_signing()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/open_signing.md),
  or `NULL`.

- update_files:

  Character vector from
  [`update_file_names()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/update_file_names.md),
  or `NULL` without updates.

- verbose:

  Logical. Whether to show the CLI's output.

## Value

Character vector. The paths of the copies in `dest`.
