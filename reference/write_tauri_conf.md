# Write the app's Tauri configuration

Writes `conf` to `<output_dir>/src-tauri/tauri.conf.json` as UTF-8,
creating `src-tauri/` when it is missing. Values wrapped in
[`I()`](https://rdrr.io/r/base/AsIs.html) stay JSON arrays; other values
of length one become scalars.

## Usage

``` r
write_tauri_conf(output_dir, conf)
```

## Arguments

- output_dir:

  Character. The generated Tauri project directory.

- conf:

  List from
  [`tauri_conf()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/tauri_conf.md).

## Value

The path of the file, invisibly.
