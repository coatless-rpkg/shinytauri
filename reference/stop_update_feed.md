# Stop a local update feed

Runs when a run ends, however it ends, so a step that fails only says so
and the next one still runs. Ctrl+C waits until both are done.

## Usage

``` r
stop_update_feed(feed)
```

## Arguments

- feed:

  List from
  [`start_update_feed()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/start_update_feed.md),
  or `NULL`.

## Value

`NULL`, invisibly.
