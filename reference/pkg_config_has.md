# Whether pkg-config finds a module

Whether pkg-config finds a module

## Usage

``` r
pkg_config_has(module, min_version = NULL)
```

## Arguments

- module:

  Character string. A pkg-config module such as `"webkit2gtk-4.1"`.

- min_version:

  Character string. The oldest version that counts, or `NULL` for any.

## Value

Logical. `TRUE` when `pkg-config --exists` (or
`--atleast-version=<min_version>`) succeeds for `module`.
