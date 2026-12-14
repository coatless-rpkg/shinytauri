# Check the update settings a build will use

Only while `updates.enabled` is true: the generic provider needs a
usable address
([`check_generic_update_url()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/check_generic_update_url.md)),
and the S3 provider and a private GitHub repository stop, since an app
cannot read them. Called from three places: by
[`validate_config()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/validate_config.md),
so for every
[`read_config()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/read_config.md);
by
[`build_tauri_app()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/build_tauri_app.md);
and by
[`build_multi_app()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/build_multi_app.md).
The two build functions take a configuration list that may not have come
through
[`read_config()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/read_config.md),
and check it before any output is deleted.
[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
has already read the configuration, so it muffles the second `http://`
warning from its build call.

## Usage

``` r
check_update_settings(config)
```

## Arguments

- config:

  List. The configuration, or `NULL`.

## Value

`config`, invisibly. Aborts with class `shinytauri_invalid_update_url`,
`shinytauri_unsupported_update_provider` or
`shinytauri_update_private_repository`, and warns with class
`shinytauri_insecure_update_url`.
