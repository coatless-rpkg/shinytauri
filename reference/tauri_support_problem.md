# Describe how far an export's Tauri is behind the newest Tauri

Tauri has released fixes only for its newest minor version, so a version
`TAURI_SUPPORTED_MINORS` or more minor versions behind the newest Tauri
on crates.io is a problem. The newest is looked up with
[`tauri_latest_version()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/tauri_latest_version.md)
under a five-second timeout, which is restored on exit. The check is
advisory, so it finds no problem when the version is `"latest"`, cannot
be read as `major.minor`, or is not a Tauri `TAURI_MAJOR` version; when
the lookup fails; or when the newest Tauri has another major version.

## Usage

``` r
tauri_support_problem(config)
```

## Arguments

- config:

  Full app configuration list.

## Value

A single sentence, or `NULL` when there is no problem to report.
