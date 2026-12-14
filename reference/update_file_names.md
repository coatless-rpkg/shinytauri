# The names of a build's update files

Tauri names a file after the app, and GitHub replaces spaces and other
characters in the names of uploaded files, so the address in the feed
would not fit. The macOS archive has no architecture in its name either,
so the files of two Macs would be the same. These names have neither
problem.

## Usage

``` r
update_file_names(app_slug, version, triple, bundles)
```

## Arguments

- app_slug:

  Character. The app's slug.

- version:

  Character. The version being built.

- triple:

  Character. The Rust target.

- bundles:

  Character vector. The bundles, from
  [`build_bundles()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/build_bundles.md).

## Value

Character vector, such as `"my-app_1.2.0_darwin-aarch64.app.tar.gz"`,
named by bundle. A bundle that cannot update an app, the disk image, has
no name here.
