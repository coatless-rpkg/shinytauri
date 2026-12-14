# How a Windows build is signed

By the first of these that is set:

- `signing.win.sign_command`, a command of the user's own, as Tauri's
  `signCommand`.

- `signing.win.certificate_thumbprint`, a certificate in the Windows
  certificate store, which Tauri signs with itself.

- `signing.win.certificate_file`, then `WIN_CSC_LINK`, then `CSC_LINK`:
  a certificate file. Tauri cannot read one, so its `signCommand` runs
  `sign-windows.ps1`, which takes the path, the password and the
  timestamp server from the environment. Tauri writes the command into
  the script of the installer, so it holds none of them.

## Usage

``` r
resolve_windows_signing(config, call = rlang::caller_env())
```

## Arguments

- config:

  List. The effective configuration.

- call:

  Environment. The call to name in the errors.

## Value

A list as
[`resolve_signing()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/resolve_signing.md)
describes, with `certificate` for a certificate file.
