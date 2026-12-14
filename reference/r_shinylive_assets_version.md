# Read the shinylive assets version R's exporter uses

The R shinylive package reads the `SHINYLIVE_ASSETS_VERSION` environment
variable first, so setting it changes the version read here.

## Usage

``` r
r_shinylive_assets_version()
```

## Value

The version as text, such as `"0.10.12"`, or `NULL` when it cannot be
read, as when the shinylive package is not installed.
