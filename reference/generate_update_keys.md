# Make the key pair that signs updates

Automatic updates need a key pair. The private key signs each update
during the build. The public key goes into the app, which installs only
updates that the private key signed.

## Usage

``` r
generate_update_keys(path, password = NULL, verbose = TRUE)
```

## Arguments

- path:

  Character string. The file to write the private key to, such as
  `"~/.tauri/my-app.key"`. The public key goes beside it, with `.pub`
  added to the name. Missing folders are created. Neither file may exist
  yet. A file in the folder of a Shiny app is refused, since the build
  would copy it into the app, and so is one in a git repository that
  does not ignore it.

- password:

  Character string or `NULL`. The password that protects the private
  key. `NULL`, the default, uses the value of
  `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`, which a build reads too and
  which keeps the password out of your scripts. When that is unset as
  well, the private key has no password. Prefer the variable: a password
  typed in the call stays in your script or in R's history. While the
  key is made, the password is on the command line of the Tauri CLI,
  which other users of this computer can see.

- verbose:

  Logical. Whether to show the public key and what to do with the two
  keys. Default `TRUE`.

## Value

The public key's text, invisibly, for the `pubkey` argument of
[`enable_auto_updates()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/enable_auto_updates.md).
Stops with class

- `shinytauri_update_key_exists` when a file is there already;

- `shinytauri_update_key_in_app` or `shinytauri_update_key_not_ignored`
  when the folder is not a safe place for the private key;

- `shinytauri_update_key_failed` when the Tauri CLI fails.

## Keep the private key safe

- Use one key pair per app. An app accepts any update signed with its
  key, so with a shared key one app could be replaced by another.

- Keep the private key and its password. Without them no one can sign an
  update that the installed apps accept, and those apps can no longer be
  updated. Their users have to install a new version by hand.

- Keep the private key out of the app folder and out of git. Whoever has
  it can send an update to every user of the app.

## Using the keys

1.  Give the public key to
    [`enable_auto_updates()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/enable_auto_updates.md),
    or write its text, or the path of the `.pub` file, as
    `updates.pubkey` in `_shinytauri.yml`. The public key is not a
    secret.

2.  Before a build, set the environment variable
    `TAURI_SIGNING_PRIVATE_KEY` to the private key's text or to the path
    of its file, and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` to its
    password. On GitHub Actions both are secrets of the repository.

## See also

[`enable_auto_updates()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/enable_auto_updates.md)

## Examples

``` r
if (FALSE) { # interactive()
key <- generate_update_keys("~/.tauri/my-app.key")
enable_auto_updates("path/to/app", owner = "me", repo = "my-app", pubkey = key)
}
```
