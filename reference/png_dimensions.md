# Width and height of a PNG image

Reads them from the IHDR chunk at the start of the file, which follows
the 8-byte PNG signature.
[`validate_icon()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/validate_icon.md)
and
[`write_tauri_icons()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/write_tauri_icons.md)
need both sides: Tauri's `icon` command refuses a non-square image
unless it is told how to fit it, and
[`icon_size()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/icon_size.md)
gives only the shorter side.

## Usage

``` r
png_dimensions(path)
```

## Arguments

- path:

  Character. Path to the file.

## Value

Named numeric vector, `c(width = , height = )` in pixels. Both are `NA`
when the file cannot be read or does not start as a PNG does.
