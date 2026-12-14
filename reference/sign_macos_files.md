# Sign the Mach-O files in a folder

Apple's notary service refuses an app with any program or library that
is not signed with a Developer ID, the hardened runtime and a timestamp.
Tauri signs none under `Contents/Resources`, and
`codesign --verify --deep` on the app does not look at them. So each
file is signed here, where it is, and then checked by itself.

## Usage

``` r
sign_macos_files(dir, signing, verbose = TRUE)
```

## Arguments

- dir:

  Character. The project's `resources` folder. It holds copies, so the
  cached runtime is not changed.

- signing:

  List from
  [`open_signing()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/open_signing.md).

- verbose:

  Logical. Whether to say how many files are signed.

## Value

The paths of the signed files, invisibly. Stops with class
`shinytauri_signing_failed` when one cannot be signed.

## Details

The signature of a framework or an app covers the files inside it, so
those are signed first.

A program keeps the entitlements it has and gets those of
`RUNTIME_ENTITLEMENTS`. A library has none: macOS reads only the
program's.

The debug symbols (`.dSYM` folders) that some R packages come with are
deleted. Their signature is kept beside the file, where Tauri removes
it, so they would be in the app unsigned. Only a debugger reads them.
