# The names of a Tauri bundle's files

tauri-bundler leaves its work files beside the bundles, such as
`dmg/bundle_dmg.sh` and `appimage/<productName>.AppDir/`, so only the
names that match are bundles.

## Usage

``` r
bundle_pattern(kind)
```

## Arguments

- kind:

  Character. A bundle from
  [`build_bundles()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/build_bundles.md),
  such as `"app"` or `"nsis"`.

## Value

Character. A regular expression for the bundle's file names.
