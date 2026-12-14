# Remove the temporary keychains of builds that were killed

Such a keychain stays unlocked and on the search list, so any program
could sign with its key. Its name has the number of the process that
made it (`is_signing_keychain()`). It is removed when that process has
ended, or when the number now belongs to a process that started later.

## Usage

``` r
remove_leftover_keychains()
```

## Value

`NULL`, invisibly. Warns as
[`remove_signing_keychain()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/remove_signing_keychain.md)
does.
