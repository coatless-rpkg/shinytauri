# Query the crates.io API

Downloads `https://crates.io/api/v1/<path>` with
[`crates_io_user_agent()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/crates_io_user_agent.md)
as the User-Agent and parses the JSON it returns. Stops with class
`shinytauri_crates_io_failed` when the download fails.

## Usage

``` r
crates_io_json(path)
```

## Arguments

- path:

  Character string. The API path after `api/v1/`, such as
  `"crates/tauri?include=default_version"`.

## Value

The parsed JSON, as nested lists
(`jsonlite::fromJSON(simplifyVector = FALSE)`).
