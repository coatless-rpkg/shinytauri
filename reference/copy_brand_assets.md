# Copy branding assets into the build

Copies the tray icon (to
[`tray_icon_file()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/tray_icon_file.md)),
or the app icon when the tray shows that (to
[`icon_asset_path()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/icon_asset_path.md)),
under `resources/`, so it lands in `resources/assets/`. The splash image
goes to `ui/assets/splash-image.png` and, for a multi-app suite, each
app's launcher icon to `ui/` joined with
[`app_icon_asset()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/app_icon_asset.md),
that is `ui/assets/apps/<id>.<ext>`: the shell pages load both relative
to themselves, and cannot reach `resources/`. The folders are created as
needed. The paths are used as given:
[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
has resolved them against the app directory, and
[`process_templates()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/process_templates.md)
has dropped optional files that do not exist.

## Usage

``` r
copy_brand_assets(output_dir, icon, config, apps = NULL)
```

## Arguments

- output_dir:

  Character. The generated Tauri project directory.

- icon:

  Character path to the app icon, or `NULL`.

- config:

  List. The effective configuration.

- apps:

  List or `NULL`. The `apps` entries of a multi-app suite.
