# Stop when an msi cannot hold the app's version or text

Windows Installer takes three numbers, at most 255, 255 and 65535, and a
fourth of at most 65535, which Tauri takes from the version's build or
else its prerelease. Tauri's msi holds its text in Windows code page
1252, and Tauri writes that text into an XML file as it is, so `&`, `<`
and `"` would break the file. Tauri finds none of this before cargo has
built the whole app, so this runs before anything is written. The
description is not checked, since no msi holds it.

## Usage

``` r
check_msi_limits(bundles, app_name, config)
```

## Arguments

- bundles:

  Character vector. The bundles, from
  [`build_bundles()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/build_bundles.md).

- app_name:

  Character string. The display name. The product name made from it
  ([`tauri_product_name()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/tauri_product_name.md))
  has the same letters.

- config:

  List. The effective configuration.

## Value

`TRUE`, invisibly, also when `bundles` has no msi. Stops with class
`shinytauri_msi_version` or `shinytauri_msi_text`.
