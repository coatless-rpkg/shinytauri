# Where shinytauri keeps its own Rust

Builds the paths from `cache_dir(create = FALSE)`, so it creates
nothing.

## Usage

``` r
rust_managed_home()
```

## Value

`list(rustup_home, cargo_home, rustup)`: `<cache>/rust/rustup`,
`<cache>/rust/cargo`, and `<cargo_home>/bin/rustup`, where rustup-init
puts the cache's own rustup.
