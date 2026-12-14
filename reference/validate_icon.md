# Validate icon file for target platform

Checks that the icon file exists and that Tauri can use it the way
[`write_tauri_icons()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/write_tauri_icons.md)
does. Tauri makes the icons for every platform from one PNG; it
recommends a square image of at least 1024x1024 pixels, and pads a
smaller side when the image is not square. An `.icns` file is used as it
is for macOS and an `.ico` file for Windows, so the other platforms keep
the default icons. Any other format is not used at all. Each of these
warns rather than errors, and the build continues:

- a PNG whose shorter side is below 1024 pixels, with class
  `shinytauri_icon_too_small`;

- a PNG that is not square, with class `shinytauri_icon_not_square`;

- an `.icns` or `.ico` file for another target platform, or a file of
  any other format, with class `shinytauri_icon_unsupported`.

## Usage

``` r
validate_icon(icon, platform = NULL)
```

## Arguments

- icon:

  Character path to icon file.

- platform:

  Character vector of target platforms.
