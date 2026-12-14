# Find signtool, which signs Windows programs

Looks where Tauri looks: at `TAURI_WINDOWS_SIGNTOOL_PATH`, then in the
newest Windows 10 or 11 SDK that the registry names.

## Usage

``` r
find_signtool()
```

## Value

Character string. The path of `signtool.exe`, or `NULL`.
