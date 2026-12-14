# Delete the resource copy in a shared cargo target folder

tauri-build copies the project's resources into
`<target_dir>/<triple>/release/resources` on every build. The bundler
reads the project, and
[`run_tauri_app()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/run_tauri_app.md)
points the binary at the project, so nothing reads that copy, and with a
bundled runtime it is large.

## Usage

``` r
clear_resource_copy(target_dir, triple)
```

## Arguments

- target_dir:

  Character. The target folder, from
  [`cargo_target_dir()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/cargo_target_dir.md).

- triple:

  Character. The Rust target.

## Value

The path of the copy, invisibly.

## Details

A copy that cannot be deleted, for example because a virus scanner or
the Windows indexer holds one of its files, gives a warning of class
`shinytauri_resource_copy_left` whose `path` field names the copy and
whose parent is the error from the delete. It never stops the build or
replaces the build's own result or error.
