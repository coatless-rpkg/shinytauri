# The entries of the feed for one target

The entries of the feed for one target

## Usage

``` r
update_platforms(dir, triple, files, address)
```

## Arguments

- dir:

  Character. The folder that holds the update files and their
  signatures.

- triple:

  Character. The Rust target.

- files:

  Character vector from
  [`update_file_names()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/update_file_names.md).

- address:

  Character. The address of the folder the files will be in, from
  [`update_addresses()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/update_addresses.md).

## Value

A list of entries, each with `signature`, the content of the signature
file, and `url`. Each file is there for the apps installed from that
kind of bundle, such as `windows-x86_64-msi`. The first one also stands
for the target itself, for an app that does not know its kind.
