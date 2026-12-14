# Build Tools Situation Report

Checks the platform build tools that Tauri needs: the Xcode Command Line
Tools on macOS; the Microsoft C++ Build Tools and the WebView2 runtime
on Windows, and clang on Windows on ARM64; the system libraries and
tools on Linux.

## Usage

``` r
sitrep_tauri_build_tools(verbose = TRUE)
```

## Arguments

- verbose:

  Logical. Whether to print detailed output. Default is TRUE.

## Value

Invisibly returns a list with build tools information: `issues`,
`recommendations`, `platform`, and `tools`. On macOS, `tools$xcode` is
`TRUE` when the Command Line Tools are found. On Windows, `tools$msvc`
is `TRUE` when the C++ Build Tools are found, `tools$msvc_path` is
where, `tools$webview2` is the WebView2 runtime version, or `NULL`, and
`tools$installers` is the list from
[`windows_installer_tools()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/windows_installer_tools.md);
on an ARM64 machine, `tools$clang` is `TRUE` when clang is found and
`tools$clang_path` is the clang a build would use. On Linux,
`tools$family` is the package manager family (`"apt"`, `"dnf"` or `NA`),
and `tools$missing` and `tools$optional_missing` are the ids of the
required and optional requirements that are missing, such as `"webkit"`.

## Examples

``` r
if (FALSE) { # interactive()
# Looks for the platform's build tools on this computer
sitrep_tauri_build_tools()
}
```
