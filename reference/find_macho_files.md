# Find the Mach-O files in a folder

Links are left out, since the file that each one points to is found too.
So are object files, which macOS never loads.

## Usage

``` r
find_macho_files(dir)
```

## Arguments

- dir:

  Character. The folder, searched with its subfolders.

## Value

Data frame with `path`, `depth`, the number of folders above, and
`program`, which is `FALSE` for a library. The deepest come first, and
at each depth the libraries.
