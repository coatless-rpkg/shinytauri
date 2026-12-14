# List the problems in the container settings

Checks, in this order:

- `image`, when set: a valid image reference whose name, before the tag
  and digest, holds at most 255 characters. With no image, the app
  builds `shinytauri/<app_slug>`, so the slug may hold at most 244
  characters.

- `tag`, when set: a letter, digit or underscore, then at most 127
  letters, digits, underscores, dots or dashes.

- `env`, when set: a map whose names are variable names other than
  `PORT` and `HOST`, each with one text, number or logical value.

- `volumes`, when set: a map of host sides to container paths. A
  container path is absolute, may end in `:ro` or `:rw`, and is not `/`
  or `/app`. A host side is a named volume or a full path (`~` and `~/`
  count as the home folder) with no `..` part, no `,`, and no `:` but a
  drive's; it is not a disk's root, the home folder or a folder above
  it, `~/.shinytauri`, a system folder, or a way to reach the container
  engine. Paths on a drive match in any case and with either slash.

## Usage

``` r
container_settings_problems(image, tag, volumes, env, app_slug)
```

## Arguments

- image, tag:

  The `container.image` and `container.tag` settings, or `NULL`.

- volumes, env:

  The `container.volumes` and `container.env` settings, or `NULL`.

- app_slug:

  Character or `NULL`. The app's slug.

## Value

A list with one entry per problem, empty when every setting passes. Each
entry is a list of `class`, the error class; `message`, a character
vector for
[`cli::cli_abort()`](https://cli.r-lib.org/reference/cli_abort.html);
and `env`, the environment that holds the values `message` names, to
pass as `.envir`.

## Details

An empty `image` or `tag` counts as unset, as the wrapper reads it.
