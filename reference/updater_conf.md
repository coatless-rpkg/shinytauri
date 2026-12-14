# The updater's settings in tauri.conf.json

The updater's settings in tauri.conf.json

## Usage

``` r
updater_conf(config, version)
```

## Arguments

- config:

  List. The effective configuration, with the public key's text in
  `updates.pubkey`.

- version:

  Character. The version being built.

## Value

The `plugins.updater` settings, or `NULL` when updates are off. A feed
over `http://`, which the updater otherwise refuses, sets
`dangerousInsecureTransportProtocol`;
[`check_generic_update_url()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/check_generic_update_url.md)
has warned about it.
