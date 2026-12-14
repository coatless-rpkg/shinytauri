# One install command for some Linux build requirements

One install command for some Linux build requirements

## Usage

``` r
linux_install_hint(deps, family)
```

## Arguments

- deps:

  List. Entries of `LINUX_BUILD_DEPS`.

- family:

  Character string. `"apt"`, `"dnf"` or `NA`.

## Value

Character string such as `"sudo apt install patchelf"`, or `NULL` when
`deps` is empty or `family` is not `"apt"` or `"dnf"`.
