# Find the MSVC C++ x64 build tools

Asks `vswhere` for the newest Visual Studio installation, of any
product, that has the
`Microsoft.VisualStudio.Component.VC.Tools.x86.x64` component.

## Usage

``` r
find_msvc(vswhere = vswhere_path())
```

## Arguments

- vswhere:

  Character string. Path to `vswhere.exe`.

## Value

Character string. The installation path, or `NULL` when `vswhere` is
absent, fails or prints nothing.
