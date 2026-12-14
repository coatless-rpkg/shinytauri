# Delete what open_signing() made

Delete what open_signing() made

## Usage

``` r
close_signing(signing)
```

## Arguments

- signing:

  List from
  [`open_signing()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/open_signing.md),
  or `NULL`.

## Value

`NULL`, invisibly. Warns with class `shinytauri_signing_keychain_left`
when the temporary keychain cannot be removed.
