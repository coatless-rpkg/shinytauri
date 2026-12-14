# Whether a Docker version reads below 28

The wrapper's rule: one leading `v` is dropped, and the digits before
the first other character are the major version. A version whose major
version cannot be read is not below 28.

## Usage

``` r
older_than_28(version)
```

## Arguments

- version:

  Character. A Docker server version, such as `"27.5.1"`.

## Value

`TRUE` when the major version reads below 28.
