# Work out how a build is signed

Every check that can be made before the build is made here, since Tauri
finds most of these problems only after it has compiled the app, and
some not at all. The tools, and the identities in the keychain, are
looked at only for a build for this system.

## Usage

``` r
resolve_signing(config, platform, call = rlang::caller_env())
```

## Arguments

- config:

  List. The effective configuration.

- platform:

  Character. The target platform.

- call:

  Environment. The call to name in the errors.

## Value

A list for
[`open_signing()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/open_signing.md):
`platform`; `conf`, what
[`tauri_conf()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/tauri_conf.md)
adds to `tauri.conf.json`; `env`, a named character vector for
[`tauri_cli_env()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/tauri_cli_env.md);
and what the platform's certificate needs.

## Details

What is missing stops when the result would be unsigned or the build
would fail, and warns otherwise. The errors have the classes

- `shinytauri_signing_tool_missing`, for a tool that is not installed;

- `shinytauri_signing_certificate_unreadable`, for a certificate that is
  neither a file nor base64 text;

- `shinytauri_signing_no_identity` and
  `shinytauri_signing_team_id_missing` for macOS;

- `shinytauri_signing_certificate_missing`,
  `shinytauri_config_file_not_found`,
  `shinytauri_signing_thumbprint_invalid` and
  `shinytauri_signing_command_invalid` for Windows;

- `shinytauri_signing_gpg_key_missing` and
  `shinytauri_signing_rpm_key_missing` for Linux.

The warnings all have class `shinytauri_signing_warning`, and one of

- `shinytauri_signing_notarize_incomplete`,
  `shinytauri_signing_notarize_skipped` and
  `shinytauri_signing_keychain_profile` for macOS;

- `shinytauri_signing_password_missing` for Windows;

- `shinytauri_signing_deb_unsigned` for Linux.
