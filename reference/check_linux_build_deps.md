# Check the Linux packages a Tauri build needs

Probes each entry of `LINUX_BUILD_DEPS`: a command on `PATH`, or a
pkg-config module at its minimum version. Without `pkg-config`, every
pkg-config entry counts as missing.

## Usage

``` r
check_linux_build_deps(os_release = "/etc/os-release", tray = FALSE)
```

## Arguments

- os_release:

  Character string. Path to the os-release file, which names the
  distribution.

- tray:

  Logical. Whether the app has a tray, which makes the app indicator
  library a required entry.

## Value

A list:

- `family`: the result of
  [`linux_distro_family()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/linux_distro_family.md).

- `missing`, `optional_missing`: ids of the missing required and
  optional entries, in table order.

- `hint`, `optional_hint`: one `"sudo apt install <pkgs>"` or
  `"sudo dnf install <pkgs>"` line for each, or `NULL` for an unknown
  family or nothing missing.

- `requirements`: what is missing, as `"<module> >= <min>"`,
  `"<module>"` or `"<command>"`, for messages on an unknown
  distribution.
