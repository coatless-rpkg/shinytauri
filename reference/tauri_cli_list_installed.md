# Tauri CLIs in the shinytauri cache for this machine

Only folders named like `2.13.0` count, so the `<version>.staging-<pid>`
folder of an install that was killed is never picked.

## Usage

``` r
tauri_cli_list_installed()
```

## Value

Character vector. The cached versions for this machine's platform and
architecture that contain a Tauri CLI, newest first.
