# Write the app's icon set

[`setup_tauri_project()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/setup_tauri_project.md)
has copied the default icons into `src-tauri/icons`. The app icon
replaces them as its format allows:

- a PNG goes through `cargo-tauri icon`, which writes every size and
  format there. A PNG that is not square is padded to a square with
  transparency (`--fit contain`), which never crops the logo; without
  the option the CLI refuses it.

- an `.icns` or `.ico` file is copied over `icon.icns` or `icon.ico`.

- any other format changes nothing:
  [`validate_icon()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/validate_icon.md)
  has already warned.

## Usage

``` r
write_tauri_icons(
  output_dir,
  icon,
  config,
  cli,
  platform = detect_current_platform(),
  verbose = TRUE
)
```

## Arguments

- output_dir:

  Character. The generated Tauri project directory.

- icon:

  Character. Path to the app icon, or `NULL` for the default icons. A
  relative path is taken from the working directory, and `~` is
  expanded.

- config:

  List. The effective configuration.

- cli:

  Character. Path to `cargo-tauri`, from
  [`ensure_tauri_cli()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/ensure_tauri_cli.md).

- platform:

  Character vector. The target platforms: `"mac"`, `"win"` or `"linux"`.
  Defaults to this system, the only one Tauri builds for.

- verbose:

  Logical. Whether to show the CLI's output.

## Value

The icon folder, invisibly.

## Details

Then, for a build for macOS, `icons.mac`, when it is an `.icns` file, is
copied over `icon.icns`, and for a build for Windows, `icons.win`, when
it is an `.ico` file, over `icon.ico`. A build for another system does
not use them and does not look for them. One that does not exist is left
out with a warning of class `shinytauri_config_file_not_found`, and the
icon made from the app icon, or the default, stays.
