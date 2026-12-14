# The first version number in a tool's output

The first version number in a tool's output

## Usage

``` r
parse_semver(x)
```

## Arguments

- x:

  Character vector, such as the output of `rustc --version`.

## Value

Character string. The first `x.y.z` in `x`, such as `"1.100.1"` from
`"rustc 1.100.1 (20ddd0171 2026-11-25)"`, or `NULL` when there is none.
