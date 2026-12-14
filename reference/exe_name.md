# Name an executable for a platform

Name an executable for a platform

## Usage

``` r
exe_name(name, platform = detect_current_platform())
```

## Arguments

- name:

  Character vector. Executable names without an extension.

- platform:

  Character string. `"mac"`, `"win"` or `"linux"`.

## Value

`name`, with `".exe"` appended on Windows.
