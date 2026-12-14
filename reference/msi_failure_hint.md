# Why WiX may have failed to make an msi

The last step of an msi, WiX's `light.exe`, runs VBScript checks, and
fails when Windows lacks VBScript. It also fails on text that the msi's
code page cannot hold, with error LGHT0311.
[`check_msi_limits()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/check_msi_limits.md)
checks the settings for that, but not the names of the app's files.

## Usage

``` r
msi_failure_hint(args, output)
```

## Arguments

- args:

  Character vector. The Tauri CLI's arguments.

- output:

  Character. What the CLI wrote to its error stream.

## Value

Character. A hint for the error message, or `NULL` when the build had no
msi or failed elsewhere.
