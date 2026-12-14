# Check that a project can try an update

Called before the app is built, which takes a while.

## Usage

``` r
check_update_rehearsal(app_dir, version, call = rlang::caller_env())
```

## Arguments

- app_dir:

  Character. The Tauri project directory.

- version:

  The `update_version` argument of
  [`run_tauri_app()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/run_tauri_app.md).

- call:

  Environment. The call to name in the errors.

## Value

`NULL`, invisibly. Stops with class

- `shinytauri_invalid_update_version` unless `version` is one text of
  three numbers, such as `"2.0.0"`, and newer than the app;

- `shinytauri_updates_not_exported` when the project was built without
  updates, so that the app has no updater;

- `shinytauri_httpuv_missing` when httpuv, which serves the feed, is not
  installed.
