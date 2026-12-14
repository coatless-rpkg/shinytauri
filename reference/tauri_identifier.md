# The app identifier as Tauri reads it

`installer.app_id`, or `com.shinytauri.<slug>` when it is unset. Tauri's
CLI refuses an identifier that holds anything but letters, digits,
hyphens and periods, and the template's own `com.tauri.dev`, so both
stop here, before the CLI runs.

## Usage

``` r
tauri_identifier(config, app_slug)
```

## Arguments

- config:

  List. The effective configuration.

- app_slug:

  Character string. The app slug.

## Value

Character string. Stops with class `shinytauri_invalid_app_id` when
Tauri would refuse the identifier.
