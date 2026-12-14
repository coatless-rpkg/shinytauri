# Stop on, or clear, an existing build output folder

The overwrite check of
[`build_tauri_app()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/build_tauri_app.md)
and
[`build_multi_app()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/build_multi_app.md).
A folder that does not exist yet is left alone. An existing one stops
the build unless `overwrite` is `TRUE`; then it is deleted, after
[`assert_safe_to_overwrite()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/assert_safe_to_overwrite.md)
has refused a protected folder such as the home folder.

## Usage

``` r
check_output_dir(
  output_dir,
  overwrite,
  verbose = TRUE,
  call = rlang::caller_env()
)
```

## Arguments

- output_dir:

  Character. The build's output folder.

- overwrite:

  Logical. Whether an existing folder may be deleted.

- verbose:

  Logical. Whether to say that the folder is deleted.

- call:

  Environment. The call to name in the error.

## Value

`NULL`, invisibly. Stops with class `shinytauri_output_exists` when the
folder exists and `overwrite` is `FALSE`.
