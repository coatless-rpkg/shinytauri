# Check the address of a generic update server

The generic provider reads `latest.json` and the update files from a
folder on a static web server. The address must be an `http://` or
`https://` URL. Plain `http://` lets anyone on the network change what
the app downloads, so it warns unless the host is `localhost` or
`127.0.0.1`. An address with a backslash, whitespace or a control
character is refused, because the updater would read it differently from
how it looks, and so is one with `?` or `#`, since the app adds file
names to it.

## Usage

``` r
check_generic_update_url(url, arg = "updates.generic.url")
```

## Arguments

- url:

  Value of `updates.generic.url`.

- arg:

  Name of the setting, used in messages.

## Value

`url`, invisibly. Aborts with class `shinytauri_invalid_update_url` when
`url` is not a single `http://` or `https://` address, and warns with
class `shinytauri_insecure_update_url` for `http://` to any other host.

## Details

[`enable_auto_updates()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/enable_auto_updates.md)
calls it for its `url` argument, and
[`check_update_settings()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/check_update_settings.md)
for `updates.generic.url`.
