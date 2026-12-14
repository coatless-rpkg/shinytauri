# Find the private update keys in a folder

Looks into the files, and follows links as the copy of an app does, so
it does not matter what a key's file is called, how
`TAURI_SIGNING_PRIVATE_KEY` spells its path, or whether the key is a
line of a file such as `.Renviron`. A file over 1 MB is data and is not
read.

## Usage

``` r
update_key_files(dir)
```

## Arguments

- dir:

  Character. The folder.

## Value

The paths of the files that hold a private key.
