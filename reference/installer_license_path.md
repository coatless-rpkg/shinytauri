# Project path of the license the Windows installers show

A plain-text license for the NSIS installer alone stays text. Any other
is RTF: a license that already is, and every license of a build with an
msi, which shows nothing else.

## Usage

``` r
installer_license_path(license_file, bundles)
```

## Arguments

- license_file:

  Character. Path to the license file, or `NULL`.

- bundles:

  Character vector. The bundles, from
  [`build_bundles()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/build_bundles.md).

## Value

Character. The path relative to the project, or `NULL` when there is no
license or no Windows installer to show it.

## Details

Tauri's msi step uses a license as it is only when the file's whole name
is `.rtf` (tauri-bundler 2.11.0 asks `Path::ends_with(".rtf")`, which
compares whole path parts). It would paste a file such as `license.rtf`
into another RTF file. So the copy has that name, in a folder of its
own.
