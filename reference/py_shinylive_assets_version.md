# Read the shinylive assets version Python's exporter uses

Runs the program
[`convert_py_to_shinylive()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/convert_py_to_shinylive.md)
exports with: the `shinylive` command when it is on the `PATH`, and
otherwise `python -m shinylive`.

## Usage

``` r
py_shinylive_assets_version()
```

## Value

The last line the program prints that is not empty, trimmed, such as
`"0.10.8"`. `NULL` when there is no Python, or the program cannot start,
fails or runs longer than 60 seconds.
