# Whether a Rust version differs from the one rust.version gives

Compares only the components `wanted` gives, so `"1.94"` matches any
1.94.x: rustup resolves `"1.94"` to the newest 1.94 patch.

## Usage

``` r
rust_version_differs(found, wanted)
```

## Arguments

- found:

  Character string. The version `rustc --version` reported, such as
  `"1.100.1"`.

- wanted:

  Character string. The `rust.version` setting, such as `"1.94"`,
  `"1.100.1"` or `"stable"`.

## Value

`TRUE` when they differ. `FALSE` when they match, or when either is not
a version number, such as `"stable"`.
