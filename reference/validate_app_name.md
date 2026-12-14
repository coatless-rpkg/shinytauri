# Validate application name

The installers are named after the app, so its name has the limit of
[`file_name_room()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/file_name_room.md).

## Usage

``` r
validate_app_name(app_name, field = "app_name", config = NULL)
```

## Arguments

- app_name:

  Character application name

- field:

  Character. Where the name came from, for the error message:
  `"app_name"` for the argument, or `"app.name"` for the config key.

- config:

  List. The effective configuration, for `app.version`.
