# Normalize the app author

`app.author` is a string `"Name <email> (url)"`, where each part is
optional, or a map with `name`, `email`, and `url` entries. Both become
the same list. Its name is the publisher in `tauri.conf.json`, and the
About dialog shows the name and writes to the email.

## Usage

``` r
normalize_app_author(x)
```

## Arguments

- x:

  The `app.author` setting.

## Value

A list with `name`, `email`, and `url` entries, each a string or `NULL`,
or `NULL` when `x` is unset or blank. Any other shape warns and returns
`NULL`.
