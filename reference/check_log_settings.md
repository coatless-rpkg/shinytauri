# Check the log settings written to shinytauri.json

`log_level` must be one of `"debug"`, `"info"`, `"warn"` or `"error"`;
otherwise this warns with class `shinytauri_invalid_log_level` and gives
`"info"`. `log_dir` must be `""` (the app's default log folder), or a
full path or a path that starts with `~/` (or `~\` for `"win"`) on at
least one of `platform`; otherwise this warns with class
`shinytauri_invalid_log_dir` and gives `""`. A full path starts with `/`
on `"mac"` and `"linux"`, and on `"win"` with a drive and a separator
(`C:\`, `C:/`) or with two separators (`\\server\share`). The app checks
the folder again on the system it runs on. `log_keep_days` must be a
whole number of days from 1 on, `FALSE` (keep all log files), or `NULL`
(the app's own default); otherwise this warns with class
`shinytauri_invalid_log_keep_days` and gives 0, which deletes nothing.

## Usage

``` r
check_log_settings(log_level, log_dir, platform = NULL, log_keep_days = NULL)
```

## Arguments

- log_level:

  The app's `log_level` setting.

- log_dir:

  The app's `log_dir` setting, `""` when unset.

- platform:

  Character vector of the target platforms (`"win"`, `"mac"`,
  `"linux"`), or `NULL` for the current one.

- log_keep_days:

  The app's `log_keep_days` setting.

## Value

`list(log_level = <chr>, log_dir = <chr>)`, and `log_keep_days = <int>`
when it is set, 0 for `FALSE`.
