# Stop the build when a link under the resources folder cannot be copied

Tauri leaves out a link to a folder without a word and stops at a dead
link; a link to a file becomes a copy of the file.

## Usage

``` r
check_resource_links(resources_dir)
```

## Arguments

- resources_dir:

  Character. The project's `resources` folder.

## Value

`TRUE`, invisibly, when every link points to a file. Otherwise stops
with class `shinytauri_resource_symlink`, naming at most 10 links and
their targets.
