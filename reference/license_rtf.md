# Write a plain-text license as RTF

The font is the one Tauri gives a license. Every character outside ASCII
is escaped, so the RTF reads the same in any code page.

## Usage

``` r
license_rtf(text)
```

## Arguments

- text:

  Character string in UTF-8.

## Value

Character string. An RTF document in ASCII, with one paragraph for each
line of `text`.
