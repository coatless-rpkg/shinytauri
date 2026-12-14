# The package manager family of a Linux distribution

Reads `ID`, then the words of `ID_LIKE`, from an os-release file, and
takes the first one it knows.

## Usage

``` r
linux_distro_family(os_release = "/etc/os-release")
```

## Arguments

- os_release:

  Character string. Path to the os-release file.

## Value

`"apt"` (Debian, Ubuntu), `"dnf"` (Fedora, RHEL, CentOS), or
`NA_character_` for any other distribution or a missing file.
