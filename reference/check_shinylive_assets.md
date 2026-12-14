# Check that a suite's R and Python shinylive apps use the same assets

R's and Python's shinylive exporters write one `shinylive/` folder for
the whole suite and skip a file that is already there, so the apps of
the language exported second would run on the first one's assets. When a
suite has shinylive apps in both languages, the assets version each
exporter uses is read, and the export stops if they differ.

## Usage

``` r
check_shinylive_assets(types, strategies)
```

## Arguments

- types:

  Character. Each app's resolved type, such as `"r-shiny"`.

- strategies:

  Character. Each app's resolved runtime strategy, in the order of
  `types`.

## Value

`TRUE`, invisibly. Otherwise an error of class
`shinytauri_shinylive_assets_differ`.

## Details

A version that cannot be read gives a warning, and the export goes on.
