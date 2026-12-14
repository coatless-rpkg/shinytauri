# Validate configuration values

Checks configuration values and warns about invalid entries. The Windows
installer flags are read with
[`config_flag()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/config_flag.md):
a quoted `"true"` or `"false"` is used with a warning, but any other
invalid value aborts, because falling back to a default would build a
different installer than the one requested. Tauri's Windows installers
are always a wizard with a page for the install folder, so
`installer.one_click: true` and
`installer.allow_to_change_installation_directory: false` warn with
class `shinytauri_installer_key_ignored`. The other settings that take
only true or false abort on anything else, a quoted value included (see
[`check_logical_settings()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/check_logical_settings.md)).
A numeric `app.version` (YAML reads `version: 1.0` as the number 1)
becomes text, with a warning of class `shinytauri_numeric_app_version`,
and so does a numeric `container.tag`, with a warning of class
`shinytauri_container_tag_number`.

## Usage

``` r
validate_config(config)
```

## Arguments

- config:

  List of configuration values

## Value

List of validated configuration
