# Warn that a runtime's checksum could not be fetched

Warn that a runtime's checksum could not be fetched

## Usage

``` r
warn_checksum_unavailable(label, version, consequence)
```

## Arguments

- label:

  Character. `"R"` or `"Python"`.

- version:

  Character. The runtime's version.

- consequence:

  Character. What goes on unchecked.

## Value

Nothing. Warns with class `shinytauri_checksum_unavailable`.
