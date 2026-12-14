# Generate a runtime manifest for auto-download

Creates the JSON manifest from which the app downloads the R runtime on
its first launch.

## Usage

``` r
generate_runtime_manifest(version, platform = NULL, arch = NULL)
```

## Arguments

- version:

  Character string. R version.

- platform:

  Character string. Target platform.

- arch:

  Character string. Target architecture.

## Value

Character string. JSON content. Warns with class
`shinytauri_checksum_unavailable` when no checksum can be fetched.
