# Replace straight double quotes with typographic ones

Tauri does not allow a straight double quote in the product name, so
[`tauri_product_name()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/tauri_product_name.md)
uses this.

## Usage

``` r
smart_quotes(x)
```

## Arguments

- x:

  A string, or `NULL`.

## Value

`x` with each `"` replaced by an opening or closing typographic quote,
or `NULL` when `x` is `NULL`.
