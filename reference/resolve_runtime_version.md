# Resolve the runtime version to use for a build

An explicit `dependencies.<runtime>.version` in config wins. For R,
unset and the literal `"latest"` both give the newest portable R for the
platform, from
[`r_portable_latest_version()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/r_portable_latest_version.md),
which falls back to the version in
`SHINYTAURI_DEFAULTS$runtime_versions` when the lookup fails. For Python
and Tauri, `"latest"` calls the live resolver and unset gives the
maintained pin in `SHINYTAURI_DEFAULTS$runtime_versions`.

## Usage

``` r
resolve_runtime_version(runtime, config, platform = NULL)
```

## Arguments

- runtime:

  One of `"r"`, `"python"`, `"tauri"`.

- config:

  Full app configuration list.

- platform:

  Character string or `NULL`. Target platform of the R lookup, `NULL`
  for the build machine. Python and Tauri ignore it.

## Value

Character version string.
