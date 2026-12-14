# Ask each container engine whether it runs

For each of Docker and Podman that
[`Sys.which()`](https://rdrr.io/r/base/Sys.which.html) finds, runs
`docker version --format {{.Server.Version}}` or `podman info`, waiting
at most 10 seconds. An engine whose command exits 0 is `"running"`, and
Docker's output is its server's version. A command that exits otherwise,
passes its limit or cannot be run leaves the engine `"not running"`.

## Usage

``` r
container_engine_states()
```

## Value

A list with one entry per engine found, each a list of `engine`
(`"docker"` or `"podman"`), `path`, `state` (`"running"` or
`"not running"`) and `version` (Docker's server version, or `NULL`).
