# Copy an update file and its signature

Copy an update file and its signature

## Usage

``` r
copy_update_file(folder, kind, to)
```

## Arguments

- folder:

  Character. The bundle's folder in cargo's output.

- kind:

  Character. The bundle.

- to:

  Character. The path of the copy. The signature goes beside it, with
  `.sig` added to the name.

## Value

`to`. Stops with class `shinytauri_update_file_missing` when Tauri wrote
no update file or no signature.
