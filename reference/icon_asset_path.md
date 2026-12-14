# Path of the app icon's copy in the resources

[`copy_brand_assets()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/copy_brand_assets.md)
copies the app icon under this name when the tray shows it, which takes
a PNG file and no `tray.icon`. The extension is kept, in lower case. The
app's own icons do not come from the copy:
[`write_tauri_icons()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/write_tauri_icons.md)
makes them from the icon file itself.

## Usage

``` r
icon_asset_path(icon)
```

## Arguments

- icon:

  Character. Path to the app icon.

## Value

Character. The icon path relative to the project's `resources`
directory, such as `"assets/icon.png"`.
