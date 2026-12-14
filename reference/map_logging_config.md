# Map the logging section onto the app section

`_shinytauri.yml` documents the log settings under a top-level
`logging:` section, while the build reads them from `app.log_dir`,
`app.log_level` and `app.log_keep_days`, which the file may also set
directly. This copies them from `logging` into `app` on the parsed YAML,
before
[`merge_config_deep()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/merge_config_deep.md)
fills in the defaults. When both spellings set a field to different
values, the `logging` value wins and a warning of class
`shinytauri_logging_conflict` names the field. Any other key under
`logging` stays in place so that
[`collect_unknown_config_keys()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/collect_unknown_config_keys.md)
reports it. A `logging` value that is not a map, such as
`logging: debug` or a list, is dropped with a warning of class
`shinytauri_invalid_logging_section`.

## Usage

``` r
map_logging_config(config)
```

## Arguments

- config:

  List. User configuration parsed from the YAML file.

## Value

`config` with the `logging` fields moved into `app`.
