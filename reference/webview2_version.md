# The installed WebView2 runtime version

Reads `pv` from the WebView2 client key under EdgeUpdate: the 32-bit
view of `HKLM`, then `HKLM`, then `HKCU`. It stops at the first key with
a version; a `pv` of `0.0.0.0` means not installed.

## Usage

``` r
webview2_version()
```

## Value

Character string such as `"131.0.2903.112"`, or `NULL`.
