# Validate build output

Checks that `<output_dir>/dist`, searched with its subfolders, holds
each bundle the build was asked for, by the name
[`bundle_pattern()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/bundle_pattern.md)
gives it.

## Usage

``` r
validate_build_output(output_dir, bundles)
```

## Arguments

- output_dir:

  Character. The generated Tauri project directory.

- bundles:

  Character vector. The bundles, from
  [`build_bundles()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/build_bundles.md).

## Value

`TRUE`, invisibly. Stops with class `shinytauri_build_output_missing`
when a bundle is missing, naming it.
