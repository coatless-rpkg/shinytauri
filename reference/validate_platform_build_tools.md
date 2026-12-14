# Check the platform's build tools

On macOS, the Xcode Command Line Tools
([`xcode_clt_path()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/xcode_clt_path.md));
on Windows, the Microsoft C++ Build Tools
([`find_msvc()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/find_msvc.md)),
and clang
([`find_arm64_clang()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/find_arm64_clang.md))
when `arch` holds `"arm64"`; on Linux, the required packages
([`check_linux_build_deps()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/check_linux_build_deps.md)),
with the app indicator library among them for an app with a tray. An
optional Linux package that is missing does not fail the check.

## Usage

``` r
validate_platform_build_tools(
  platform = detect_current_platform(),
  os_release = "/etc/os-release",
  arch = detect_current_arch(),
  tray = FALSE
)
```

## Arguments

- platform:

  Character string. `"mac"`, `"win"` or `"linux"`.

- os_release:

  Character string. Path to the os-release file, which names the Linux
  distribution.

- arch:

  Character vector. The architectures the build is for, such as
  `c("x64", "arm64")`.

- tray:

  Logical. Whether the app has a tray. Only Linux reads it.

## Value

Invisibly, `list(platform, tool)`, where `tool` is
`"Xcode Command Line Tools"`, `"Microsoft C++ Build Tools at <path>"` or
`"Linux packages"`. Aborts with class `shinytauri_xcode_missing`,
`shinytauri_msvc_missing`, `shinytauri_clang_missing` or
`shinytauri_linux_deps_missing`.
