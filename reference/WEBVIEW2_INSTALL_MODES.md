# How the Windows installer gets WebView2

Maps each `installer.webview2` value to the `webviewInstallMode` type
Tauri writes into the Windows installer.

## Usage

``` r
WEBVIEW2_INSTALL_MODES
```

## Format

A named character vector, setting value to Tauri type:

- download:

  `"downloadBootstrapper"`: the installer downloads the WebView2
  bootstrapper and runs it, which needs an internet connection (the
  default)

- embed:

  `"embedBootstrapper"`: the installer holds the WebView2 bootstrapper
  (about 1.8 MB), which still needs an internet connection

- offline:

  `"offlineInstaller"`: the installer holds the full WebView2 installer
  (about 127 MB) and needs no internet connection

- skip:

  `"skip"`: the installer does not install WebView2
