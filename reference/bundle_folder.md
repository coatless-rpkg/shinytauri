# The folder of a Tauri bundle

tauri-bundler writes each kind of bundle into its own folder under
`<target>/<triple>/release/bundle/`.

## Usage

``` r
bundle_folder(kind)
```

## Arguments

- kind:

  Character. A bundle from
  [`build_bundles()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/build_bundles.md),
  such as `"app"` or `"nsis"`.

## Value

Character. The folder name: `"macos"` for the app, otherwise `kind`
itself.
