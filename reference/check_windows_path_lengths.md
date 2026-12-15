# Stop a Windows build when its installer could not open a resource

makensis and WiX open each resource by the path that tauri-cli gives
them, `<project>/src-tauri/../resources/<file>`. Neither opens a path of
260 characters or more, whatever Windows' long path setting. A bundled
Python runtime holds files 145 characters deep in `resources`, so a
project folder of about 100 characters is enough. Without this check the
build would fail only after Rust had compiled the app, with one line
from makensis.

## Usage

``` r
check_windows_path_lengths(project_dir, limit = 259L)
```

## Arguments

- project_dir:

  Character. The Tauri project directory.

- limit:

  Integer. The longest path the installer builders open: Windows'
  `MAX_PATH`, 260, less the character that ends the string.

## Value

`TRUE`, invisibly, when every path fits. Otherwise stops with class
`shinytauri_windows_path_too_long`. Its `paths` field holds the paths
that are too long, longest first. Its `room` field is the length of the
longest project folder path that fits them all.

## Details

tauri-cli runs in the folder that processx gives it, which
[`normalizePath()`](https://rdrr.io/r/base/normalizePath.html) has made
absolute, on Windows with long names for short ones and links followed,
so the check measures that form too.
