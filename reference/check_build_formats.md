# Check the extra installer formats

Check the extra installer formats

## Usage

``` r
check_build_formats(formats)
```

## Arguments

- formats:

  The `build.formats` setting.

## Value

The names in `formats` that are in
[EXTRA_FORMATS](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/EXTRA_FORMATS.md),
once each, or `NULL` when there are none. Warns with class
`shinytauri_invalid_format` about any other value.
