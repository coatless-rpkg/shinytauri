# File name of the tray icon in the build

[`copy_brand_assets()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/copy_brand_assets.md)
copies `tray.icon` into `resources/assets/` under this name. The file
keeps its own name unless that is the name of the app icon's copy (see
[`icon_asset_path()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/icon_asset_path.md)),
ignoring case. Then it gets a `tray-` prefix.

## Usage

``` r
tray_icon_file(tray_icon, icon = NULL)
```

## Arguments

- tray_icon:

  Character. Path to the tray icon.

- icon:

  Character path to the app icon, or `NULL`.

## Value

Character. The file name of the copy in `resources/assets/`.
