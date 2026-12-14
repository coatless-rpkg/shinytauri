# Whether a Tauri project builds with the tray

Whether a Tauri project builds with the tray

## Usage

``` r
project_selects_tray(project_dir)
```

## Arguments

- project_dir:

  Character. A Tauri project directory from
  [`build_tauri_app()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/build_tauri_app.md).

## Value

`TRUE` when `build.features` in the project's `tauri.conf.json`, which
[`tauri_conf()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/tauri_conf.md)
writes, holds `"tray"`, otherwise `FALSE`.
