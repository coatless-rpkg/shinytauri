# Look up the newest release of a Tauri crate on crates.io

Reads the crate's `default_version` from crates.io: its newest version
that is neither yanked nor a prerelease. Used when
`dependencies.tauri.version` is `"latest"`, and by
[`tauri_support_problem()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/tauri_support_problem.md).
Stops with class `shinytauri_crates_io_failed` when crates.io cannot be
reached or gives no `default_version`.

## Usage

``` r
tauri_latest_version(crate = "tauri")
```

## Arguments

- crate:

  Character string. The crate's name, such as `"tauri"` or
  `"tauri-cli"`.

## Value

Character version string (e.g. `"2.13.0"`).
