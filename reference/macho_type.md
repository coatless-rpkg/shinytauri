# The type of a Mach-O file

Reads the start of the file. A universal file holds one Mach-O file for
each architecture, and has the type of the first.

## Usage

``` r
macho_type(path)
```

## Arguments

- path:

  Character. Path to a file.

## Value

Integer. Apple's number for the type, such as 2 for a program and 6 for
a library, or `NA` for any other file. A Java class file starts with the
same four bytes as a universal file, but then has its version, 45 or
more, where the other counts its architectures.
