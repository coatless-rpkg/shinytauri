# System Requirements Situation Report

Checks system requirements for shinytauri: the operating system and
architecture, R, the Rust toolchain and the Tauri CLI, Python, container
engines and the cache. It asks each of Docker and Podman that it finds
whether its engine runs, waiting at most 10 seconds for each. A missing
or stopped engine is not an issue: only the container strategy needs
one.

## Usage

``` r
sitrep_tauri_system(verbose = TRUE)
```

## Arguments

- verbose:

  Logical. Whether to print detailed output. Default is TRUE.

## Value

Invisibly returns a list with diagnostic information. Among it,
`container_engine` is the first of Docker and Podman found, and
`container_engines` lists each one found as a list of `engine`, `path`,
`state` (`"running"` or `"not running"`) and `version` (Docker's server
version, or `NULL`).

## Examples

``` r
if (FALSE) { # interactive()
# Starts Rust, Python, Docker and Podman to ask for their versions
sitrep_tauri_system()

# Get diagnostic info without printing
info <- sitrep_tauri_system(verbose = FALSE)
}
```
