# Find a system rustup

Looks on `PATH`, then in `<CARGO_HOME>/bin`, where `CARGO_HOME` defaults
to `.cargo` in the home directory (`USERPROFILE` on Windows, `HOME`
elsewhere).

## Usage

``` r
find_system_rustup()
```

## Value

Character string. The path to `rustup`, or `NULL`.
