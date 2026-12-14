# Whether an executable is a rustup proxy

Tells whether `path` is `rustup` under another name, without running
either.

## Usage

``` r
is_rustup_proxy(path, rustup)
```

## Arguments

- path:

  Character string. Path to an executable such as `cargo`.

- rustup:

  Character string. Path to `rustup`.

## Value

`TRUE` when `path` is `rustup` in one of those forms, otherwise `FALSE`,
including when either file does not exist.

## Details

rustup answers as `cargo`, `rustc` and its other tools when called by
their names, so a `cargo` on `PATH` can be rustup itself in one of three
forms:

- a symbolic link to it, as Arch's and Debian's rustup packages install
  in `/usr/bin`;

- a hard link to it in its own directory, as rustup-init installs in
  `~/.cargo/bin`;

- a wrapper script in its own directory, as Homebrew's `rustup`
  installs.

Reads only file metadata and the first two bytes of `path`.
