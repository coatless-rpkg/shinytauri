# Copy the Windows installers' license into the build

The file named by `installer.license_file` is copied to
[`installer_license_path()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/installer_license_path.md),
which `tauri.conf.json` names.
[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
has already resolved the path against the app directory; a config passed
directly to
[`build_tauri_app()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/build_tauri_app.md)
uses paths relative to the working directory.

## Usage

``` r
copy_installer_license(output_dir, config, bundles)
```

## Arguments

- output_dir:

  Character. The Tauri project directory.

- config:

  List. The effective configuration.

- bundles:

  Character vector. The bundles, from
  [`build_bundles()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/build_bundles.md).

## Value

Invisibly, the path of the copy, or `NULL` when no license is set or no
Windows installer is built. Stops with class
`shinytauri_license_not_found` when the file does not exist.

## Details

An RTF license is copied as it is. The copy of any other is UTF-8
without a byte order mark: Tauri's NSIS step puts a UTF-8 mark in front
of every license, whatever its encoding. For an msi the text becomes RTF
([`license_rtf()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/license_rtf.md)),
since Tauri would paste it into an RTF file without escaping it.
