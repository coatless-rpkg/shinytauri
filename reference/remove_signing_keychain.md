# Delete a temporary keychain

Takes it off the user's search list first. Other changes that were made
to the list meanwhile, as by another build, stay.

## Usage

``` r
remove_signing_keychain(path)
```

## Arguments

- path:

  Character. The keychain's path.

## Value

`NULL`, invisibly. Warns with class `shinytauri_signing_keychain_left`
when it is still there afterwards.
