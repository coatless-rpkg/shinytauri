# Warn about settings an installer does not follow

Warn about settings an installer does not follow

## Usage

``` r
warn_installer_settings(bundles, app_name, config)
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

`NULL`, invisibly. Warns with class

- `shinytauri_msi_per_machine` when an msi is built with
  `installer.per_machine: false`.

- `shinytauri_linux_package_name` when a deb or an rpm is built and the
  app's name has letters outside ASCII. Tauri makes the package name
  from it, and Debian allows only `a-z`, `0-9`, `+`, `-` and `.` there.

- `shinytauri_license_html` when a Windows installer would show the
  source of an HTML license.
