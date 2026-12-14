# Complete the signing of a Windows build in its project

Tauri asks signtool whether each `.exe` and `.dll` file in `resources/`
is signed already, also when `signing.win.sign_command` signs them. It
would stop for a missing signtool only after it has compiled the app.

## Usage

``` r
prepare_windows_signing(
  output_dir,
  signing,
  product_name,
  call = rlang::caller_env()
)
```

## Arguments

- output_dir:

  Character. The Tauri project directory.

- signing:

  List from
  [`open_signing()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/open_signing.md).

- product_name:

  Character. The app's name, which Windows shows with the signature.

- call:

  Environment. The call to name in the error.

## Value

`signing`, with what `sign-windows.ps1` needs when that signs the app.
Stops with class `shinytauri_signing_tool_missing`.
