# Stop or warn when app text contains `$`

The tools that build Tauri's Windows installers start a variable with
`$` (NSIS, for the `.exe`) or `$(` (WiX, for the msi). Tauri escapes the
text it gives to NSIS but not the text it gives to WiX, so this check is
stricter than an `.exe` needs. A `$` in the app name, description,
author's name, or copyright stops an export that builds a Windows
installer, before any conversion, and warns for any other.

## Usage

``` r
check_installer_text(app_name, config, windows)
```

## Arguments

- app_name:

  Character string. The display name.

- config:

  List. The effective configuration.

- windows:

  Logical. Whether the export builds a Windows installer.

## Value

Invisible `TRUE`; aborts or warns when a value contains `$`.
