# Join the update feeds of several builds

A build writes `latest.json` for the system it ran on. An update for
several systems needs one file that has them all, since the installed
apps read only one. Build the same version on each system, then join the
files before you publish them.

## Usage

``` r
merge_latest_json(files, path)
```

## Arguments

- files:

  Character vector. The paths of the `latest.json` files.

- path:

  Character string. The file to write, such as `"dist/latest.json"`, in
  a folder that exists. An existing file is replaced.

## Value

`path`, invisibly. Stops with class `shinytauri_update_feed_unreadable`
when a file is not an update feed, with class
`shinytauri_update_feed_conflict` when the files are for different
versions, or when two of them have different update files for the same
system, and with class `shinytauri_update_feed_not_written` when `path`
cannot be written.

## See also

[`enable_auto_updates()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/enable_auto_updates.md)

## Examples

``` r
# The feeds of a macOS build and a Windows build, shortened
mac <- tempfile(fileext = ".json")
writeLines('{"version": "1.2.0", "platforms": {"darwin-aarch64":
  {"signature": "abc", "url": "https://example.com/my-app.app.tar.gz"}}}', mac)
win <- tempfile(fileext = ".json")
writeLines('{"version": "1.2.0", "platforms": {"windows-x86_64":
  {"signature": "def", "url": "https://example.com/my-app-setup.exe"}}}', win)

feed <- merge_latest_json(c(mac, win), file.path(tempdir(), "latest.json"))
names(jsonlite::read_json(feed)$platforms)
#> [1] "darwin-aarch64" "windows-x86_64"

unlink(c(mac, win, feed))
```
