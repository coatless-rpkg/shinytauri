# Where the Xcode command line tools are

The active developer directory, which `xcode-select -p` prints: the
Command Line Tools, or an Xcode app that carries them.

## Usage

``` r
xcode_clt_path()
```

## Value

Character string. The trimmed output of `xcode-select -p`, or `NULL`
when it fails or prints nothing.
