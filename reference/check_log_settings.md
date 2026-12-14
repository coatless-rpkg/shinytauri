# Check the log settings written to shinytauri.json

`log_level` must be one of `"debug"`, `"info"`, `"warn"` or `"error"`;
otherwise this warns with class `shinytauri_invalid_log_level` and gives
`"info"`. `log_dir` must be `""` (the app's default log folder), or a
full path or a path that starts with `~/` (or `~\` for `"win"`) on at
least one of `platform`; otherwise this warns with class
`shinytauri_invalid_log_dir` and gives `""`. A full path starts with `/`
on `"mac"` and `"linux"`, and on `"win"` with a drive and a separator
(`C:\`, `C:/`) or with two separators (`\\server\share`). The app checks
the folder again on the system it runs on.

## Usage

``` r
check_log_settings(log_level, log_dir, platform = NULL)
```

## Arguments

- log_level:

  The app's `log_level` setting.

- log_dir:

  The app's `log_dir` setting, `""` when unset.

- platform:

  Character vector of the target platforms (`"win"`, `"mac"`,
  `"linux"`), or `NULL` for the current one.

## Value

`list(log_level = <chr>, log_dir = <chr>)`.
