# Check the ids, names and descriptions of a suite's apps

An app id must be 1 to 64 ASCII letters, digits, `_` or `-`, starting
with a letter or digit. It must not be `shinylive` in any case, the
folder every shinylive app shares, nor a name Windows keeps for a device
(`CON`, `PRN`, `AUX`, `NUL`, `COM1` to `COM9`, `LPT1` to `LPT9`) in any
case. No two ids of the suite may differ only in case, since macOS and
Windows would give both apps one folder.

## Usage

``` r
check_suite_app_ids(apps, call = rlang::caller_env())
```

## Arguments

- apps:

  List. The suite's `apps` entries.

- call:

  The environment the error names as its call.

## Value

`TRUE`, invisibly, when every app passes. Otherwise an error of class
`shinytauri_invalid_app_id` or `shinytauri_invalid_app_field`.

## Details

A missing or empty id, and two ids that are exactly equal, are left to
[`validate_multi_app_config()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/validate_multi_app_config.md),
which has its own messages for them. Call this function first: that one
stops with an error of no class on an id or name that is not text, as
YAML reads `id: 2048`.

An app's `name`, when given, must be one piece of text that is not `NA`,
as in
[`validate_suite_entries()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/validate_suite_entries.md):
YAML reads `name: 2048` as a number and `name: NO` as a logical, so the
error asks for quotes. An app's `description`, when given, must be one
value that is not `NA`. A number or a logical is allowed there; the
manifest holds it as text.
