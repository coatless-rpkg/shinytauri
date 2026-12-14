# Write the app's settings for the wrapper

Writes `<output_dir>/resources/shinytauri.json`, which the wrapper reads
at start-up: the app's name, slug and version, the backend and its
settings, the server port, the window size, the shutdown timeout, the
log settings, which
[`check_log_settings()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/check_log_settings.md)
checks first, and the menu, tray and About settings from
[`check_shell_settings()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/check_shell_settings.md).
An app with no About text gets no `about` member, and one without
updates no `updates` member, which is what keeps its updater off. The
version is the one Tauri reads (see
[`tauri_app_version()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/tauri_app_version.md)).
Creates the `resources/` folder when it is missing.

## Usage

``` r
write_shinytauri_json(output_dir, vars, platform = NULL)
```

## Arguments

- output_dir:

  Character. The generated Tauri project directory.

- vars:

  Named list from
  [`generate_template_variables()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/generate_template_variables.md).

- platform:

  Character vector of the target platforms (`"win"`, `"mac"`, `"linux"`)
  the log folder is judged for, or `NULL` for the current one.

## Value

The path of the file, invisibly.
