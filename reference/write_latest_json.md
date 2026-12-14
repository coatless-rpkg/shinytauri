# Write the feed of an update

Write the feed of an update

## Usage

``` r
write_latest_json(
  path,
  version,
  platforms,
  pub_date = format(Sys.time(), "%Y-%m-%dT%H:%M:%SZ", tz = "UTC"),
  notes = NULL
)
```

## Arguments

- path:

  Character. The file to write.

- version:

  Character. The version that the feed offers.

- platforms:

  List from
  [`update_platforms()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/update_platforms.md).

- pub_date:

  Character or `NULL`. When it was published, as RFC 3339. The updater
  refuses a feed with any other text here.

- notes:

  Character or `NULL`. What is new.

## Value

`path`, invisibly.
