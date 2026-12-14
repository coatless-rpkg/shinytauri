# Warn when the tray cannot read its icon

The tray shows `tray.icon`, or else the app icon. The wrapper reads only
PNG files, on every platform, and shows a default icon instead of any
other file, which
[`write_shinytauri_json()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/write_shinytauri_json.md)
leaves out. When the tray is enabled, this warns about a file that is
not a PNG, judging it by its extension.

## Usage

``` r
check_tray_icon(config, icon, platform = NULL)
```

## Arguments

- config:

  List. The effective configuration.

- icon:

  Character path to the app icon, or `NULL`.

- platform:

  Character vector of target platforms (`"mac"`, `"win"`, `"linux"`), or
  `NULL` for the current platform.

## Value

Invisibly, the target platforms when the tray cannot read the file, or
else `character(0)`.
