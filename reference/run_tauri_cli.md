# Run the Tauri CLI on the generated project

Runs `cli` with `args` in `<project_dir>/src-tauri`, where
`tauri.conf.json` is. This is the one place the build runs
`cargo-tauri`, so tests mock it.

## Usage

``` r
run_tauri_cli(cli, args, project_dir, env = "current", verbose = TRUE)
```

## Arguments

- cli:

  Character. Path to `cargo-tauri`, from
  [`ensure_tauri_cli()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/ensure_tauri_cli.md).

- args:

  Character vector. The arguments.

- project_dir:

  Character. The generated Tauri project directory.

- env:

  Character vector. The environment for
  [`processx::run()`](http://processx.r-lib.org/reference/run.md), such
  as the one
  [`rust_subprocess_env()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/rust_subprocess_env.md)
  returns. `"current"` passes this R session's environment.

- verbose:

  Logical. Whether to show the CLI's output as it runs.

## Value

The [`processx::run()`](http://processx.r-lib.org/reference/run.md)
result, invisibly. Stops with class `shinytauri_tauri_cli_failed` when
the CLI exits with another status than 0, naming the command and, when
its output was not shown, giving the last 20 lines of it, without
secrets
([`mask_secrets()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/mask_secrets.md)).
A failed msi gets the hint of
[`msi_failure_hint()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/msi_failure_hint.md).

## Details

A build whose AppImage could not be packed runs once more with
`--verbose`. Packing can fail by chance, and Tauri gives the messages of
`linuxdeploy`, the tool that packs, only with that option.

A build whose disk image could not be made runs once more too. macOS can
keep a new disk image busy, for example while it scans it, for longer
than Tauri's script waits. The second run uses another name and another
place to mount, so the image that the first one left does not matter.
