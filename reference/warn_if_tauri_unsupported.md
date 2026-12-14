# Warn when an export uses a Tauri that is out of date

Warns, with the sentence from
[`tauri_support_problem()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/tauri_support_problem.md),
when the Tauri version an export uses is `TAURI_SUPPORTED_MINORS` or
more minor versions behind the newest Tauri. Stays silent otherwise,
including when the lookup fails.

## Usage

``` r
warn_if_tauri_unsupported(config)
```

## Arguments

- config:

  Full app configuration list.

## Value

`NULL`, invisibly.
