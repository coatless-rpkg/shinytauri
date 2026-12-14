# Start a local update feed

Serves a folder that holds only `latest.json`, which offers `version`
for every system, on a free port of `127.0.0.1`. The update files it
names do not exist, so a download fails. httpuv answers from a thread of
its own, also while R waits for the app. Only a request to that address
gets an answer, so that no website the user has open can read the feed.

## Usage

``` r
start_update_feed(version, call = rlang::caller_env())
```

## Arguments

- version:

  Character. The version to offer.

- call:

  Environment. The call to name in the error.

## Value

A list: `url`, the address of `latest.json`; `dir`, the folder; and
`server`, from
[`httpuv::startServer()`](https://rstudio.github.io/httpuv/reference/startServer.html).
Stops with class `shinytauri_update_feed_failed` when the server does
not start.

## Details

Stop it with
[`stop_update_feed()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/stop_update_feed.md),
whatever happens. Register that first:

    feed <- NULL
    on.exit(stop_update_feed(feed), add = TRUE)
    feed <- start_update_feed(version)
