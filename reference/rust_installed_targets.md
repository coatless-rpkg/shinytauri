# Targets whose standard library a Rust sysroot has

Targets whose standard library a Rust sysroot has

## Usage

``` r
rust_installed_targets(sysroot)
```

## Arguments

- sysroot:

  Character string. The output of `rustc --print sysroot`.

## Value

Character vector. The sorted names of the directories under
`<sysroot>/lib/rustlib` that contain a `lib` directory, such as
`"aarch64-apple-darwin"`. Folders such as `etc` and `src` have none.
