# Run the checks that come before a Tauri build writes anything

[`build_tauri_app()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/build_tauri_app.md)
and
[`build_multi_app()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/build_multi_app.md)
both run these steps, in this order, before they write or download
anything:

- [`check_tauri_build_host()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/check_tauri_build_host.md),
  first, so a target for another system stops with its own error rather
  than in
  [`rust_target_triple()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/rust_target_triple.md).
  Every target left is then this system, so repeats are dropped.

- [`tauri_identity()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/tauri_identity.md),
  then
  [`check_container_settings()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/check_container_settings.md)
  when `container` is `TRUE`.

- [`resolve_updates()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/resolve_updates.md),
  whose key
  [`check_update_key()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/check_update_key.md)
  tries once the Tauri CLI is there.

- `app.author`, normalized once, since
  [`process_templates()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/process_templates.md)
  and
  [`tauri_conf()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/tauri_conf.md)
  both read it and a malformed value should warn once.

- `build.formats`, checked again with
  [`check_build_formats()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/check_build_formats.md)
  for a config that did not come from a file, then
  [`check_msi_limits()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/check_msi_limits.md)
  and
  [`warn_installer_settings()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/warn_installer_settings.md).

- [`validate_rust_toolchain()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/validate_rust_toolchain.md)
  for each target's Rust triple,
  [`ensure_tauri_cli()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/ensure_tauri_cli.md)
  and
  [`validate_platform_build_tools()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/validate_platform_build_tools.md),
  which on Linux also checks the app indicator library when
  `tray.enabled` is true.

- For a signed build,
  [`resolve_signing()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/resolve_signing.md)
  before those three, and
  [`open_signing()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/open_signing.md)
  last. The caller passes the result to
  [`close_signing()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/close_signing.md)
  when it ends.

## Usage

``` r
tauri_front_steps(
  platform,
  arch,
  config,
  app_name,
  sign = FALSE,
  container = FALSE,
  verbose = TRUE,
  call = rlang::caller_env()
)
```

## Arguments

- platform:

  Character vector. The target platforms.

- arch:

  Character vector. The target architectures.

- config:

  List. The effective configuration, or `NULL`.

- app_name:

  Character. The app's name, or the suite's.

- sign:

  Logical. The build's `sign` argument.

- container:

  Logical. Whether the build has a container app, whose settings are
  then checked. Each build says when it has one.

- verbose:

  Logical. Passed to
  [`ensure_tauri_cli()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/ensure_tauri_cli.md),
  and whether to name the formats in `build.formats` that this system
  does not build.

- call:

  Environment. The call to name in the host and container errors.

## Value

A list: `platform`, the targets without repeats; `identity`, from
[`tauri_identity()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/tauri_identity.md);
`config`, with `app.author` and `build.formats` normalized and the
public key's text in `updates.pubkey`; `cli`, the path of the Tauri CLI;
`update_env`, the `env` of
[`resolve_updates()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/resolve_updates.md),
or `NULL` without updates; and `signing`, from
[`open_signing()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/open_signing.md),
or `NULL` for an unsigned build.
