# Automatic Updates

An app can look for a newer version of itself, download it, and install
it. You sign each version with a private key and publish it on GitHub or
on a web server. The app accepts only files that were signed with that
key.

This works for R and Python apps, with every
[strategy](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/runtime-strategies.md),
on macOS, Windows and Linux.

![Two lines that meet. You build version 1.1.0, signed with your private
key, and publish it on GitHub or a web server as latest.json and the
update files. Your user's app, version 1.0.0, finds them, asks,
downloads the update, checks it with the public key in the app, and
restarts as 1.1.0.](../reference/figures/update-flow.svg)![Two lines
that meet. You build version 1.1.0, signed with your private key, and
publish it on GitHub or a web server as latest.json and the update
files. Your user's app, version 1.0.0, finds them, asks, downloads the
update, checks it with the public key in the app, and restarts as
1.1.0.](../reference/figures/update-flow-dark.svg)

How a new version reaches the people who have the old one.

## Quick start

1.  **Make a key pair**, once for each app. Choose a password first, and
    set it as the environment variable
    `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` outside your script, for
    example in `~/.Renviron`. This call and the build both read it
    there. Without it, the key has no password.

    ``` r

    key <- generate_update_keys("~/.tauri/my-app.key")
    ```

2.  **Turn updates on.** This writes the settings and the public key
    into `_shinytauri.yml`:

    ``` r

    enable_auto_updates("my-app", owner = "me", repo = "my-app", pubkey = key)
    ```

3.  **Build** with the private key in the environment:

    ``` r

    Sys.setenv(TAURI_SIGNING_PRIVATE_KEY = "~/.tauri/my-app.key")
    export("my-app", "build")
    ```

4.  **Publish** the files in `build/tauri-app/dist` as the GitHub
    release `v1.0.0`.

For the next version, raise `app.version` in `_shinytauri.yml`, build,
and publish again. People who have 1.0.0 are then offered the new one.

Only a copy that was built with updates on can update itself. Someone
who has an older one installs the first such version by hand.

## The signing key

[`generate_update_keys()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/generate_update_keys.md)
writes two files: the private key, and the public key with `.pub` added
to the name. It never replaces a key that exists, and it refuses a
folder that would put the private key into your app or your git
repository.

- **The public key goes into the app.** It is no secret. Set it with
  `pubkey`, or as `updates.pubkey` in `_shinytauri.yml`, as text or as
  the path of the `.pub` file.
- **The private key signs each update.** It comes from the environment
  variable `TAURI_SIGNING_PRIVATE_KEY`, as its text or its path, and its
  password from `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`.

Before it compiles anything, a build checks that the key and its
password work and that they fit the public key.

> **Keep the private key safe**
>
> If you lose it, the copies that people have installed can never be
> updated again: they accept no other key. Whoever else has it can sign
> an update that your users’ copies accept. Keep a copy and its password
> in a password manager, and make one key pair for each app.

This key is not a code signing certificate. It tells an installed app
that an update is yours. A certificate tells macOS or Windows who made
the app, and you need it for the first install: see [Code
Signing](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/code-signing.md).

## Pick a publish host

| Provider | Where the files are | What it needs |
|----|----|----|
| `"github"` | The releases of a GitHub repository | The repository must be public |
| `"generic"` | A folder on any web server | An `https://` address |

An S3 bucket and a private GitHub repository are not supported, and stop
the build. An app would need a token to read a private repository, and
everyone who has the app could take that token out. If your code is
private, publish the releases in a second, public repository, or use
`"generic"`.

## What a build makes

With updates on, `dist` holds three more kinds of files beside the
installers:

[TABLE]

An `msi`, `deb` or `rpm` gets an update file as well when you build one.
An installed app takes the file of the kind that it was installed from.

Keep the names: `latest.json` holds the full address of each file.

### Several systems

Each system builds its own `latest.json`, and the app reads only one.
Build the same version everywhere, join the files, and publish the
result:

``` r

merge_latest_json(
  c("mac/latest.json", "windows/latest.json", "linux/latest.json"),
  "latest.json"
)
```

The workflow in [Building with GitHub
Actions](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/github-actions.md)
builds, joins and publishes for you.

## GitHub Releases

``` r

enable_auto_updates(
  "my-app",
  provider = "github",
  owner = "me",
  repo = "my-app",
  pubkey = "~/.tauri/my-app.key.pub"
)
export("my-app", "build")
```

Create a release with these three things right:

1.  **The tag is `v` and the version**, such as `v1.1.0` for
    `app.version: "1.1.0"`. The addresses in `latest.json` contain it.
2.  **All files of `dist` are in it**, with one `latest.json` for all
    systems. On macOS leave out the `.app`, since the disk image holds
    it.
3.  **It is published, and is the latest release.** The app reads
    `releases/latest/download/latest.json`, and GitHub leaves drafts and
    prereleases out of that. So a prerelease reaches nobody by itself.

## Generic HTTP

Any server that offers files from a folder works:

``` r

enable_auto_updates(
  "my-app",
  provider = "generic",
  url = "https://updates.example.com/my-app/",
  pubkey = "~/.tauri/my-app.key.pub"
)
export("my-app", "build")
```

Upload the update files to that folder, and `latest.json` last, so that
no app reads about a file that is not there yet.

The address is that of a folder, without `?` or `#`, and without a
backslash or a space. An `http://` address gives a warning, unless the
host is `localhost` or `127.0.0.1`. The address goes into the app, so
people who have the app go on asking there: do not give it up.

## What the user sees

1.  Three seconds after the window opens, the app looks for an update.
    It says nothing unless it finds one.
2.  **Version 1.1.0 is available**, with **Download** and **Later**.
3.  The app downloads the file and checks its signature, while the user
    goes on working.
4.  **A new version has been downloaded. Restart now to apply the
    update?**, with **Restart** and **Later**.
5.  **Restart** stops the app and its server, installs the update, and
    starts the new version.

Help \> Check for Updates looks at any time, and always answers, also
when the app is up to date or the check failed.

If an update cannot be installed, the app says so and goes on with the
version that it has.

### When the system asks for a password

Most installs update without one. These ask for an administrator:

| Installed from | Asks for an administrator |
|----|----|
| macOS disk image | Only when the user may not change the app where it lies, such as a standard user with the app in `/Applications` |
| Windows `.exe` | Only when you built it with `installer.per_machine: true` |
| Windows `msi` | Always |
| Linux AppImage | Never: the app replaces its own file and keeps the file’s name, so the user must be able to write to that folder |
| Linux `deb` or `rpm` | Always |

### Which copies update

On macOS the app must be a copy that the user moved out of the disk
image, into Applications or another folder. On Linux it must be an
AppImage or an installed `deb` or `rpm`. In any other copy, and in one
that runs from a build folder, Help \> Check for Updates says **Updates
work only in the installed app**.

## Configuration

``` yaml
updates:
  enabled: true
  provider: "github"        # or "generic"
  pubkey: "dW50cnVzdGVkIGNvbW1lbnQ6..."   # or the path of the .pub file
  check_on_startup: true
  auto_download: false
  auto_install: false

  github:
    owner: "me"
    repo: "my-app"

  generic:
    url: "https://updates.example.com/my-app/"
```

| Setting | Default | What it does |
|----|----|----|
| `check_on_startup` | `true` | Looks for an update when the app starts. With `false`, only Help \> Check for Updates does, so keep the menu on |
| `auto_download` | `false` | Downloads an update without asking, then offers the restart |
| `auto_install` | `false` | After **Later**, installs the downloaded update when the user quits the app. The password question of the table above then comes at that moment |

Without `auto_install`, a user who chose **Later** is asked again at the
next start, and the file is downloaded again.

To bring a fix to everyone soon, turn both on:

``` yaml
updates:
  auto_download: true
  auto_install: true
```

[`enable_auto_updates()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/enable_auto_updates.md)
writes `_shinytauri.yml` anew, which drops the comments in it. It sets
these three to its own arguments, and keeps a public key that is there.
To see the current settings:

``` r

check_auto_update_status("my-app")
```

## Try the update check locally

This shows what your users will see, without a release. It needs the
httpuv package:

``` r

run_tauri_app("build/tauri-app", update_version = "2.0.0")
```

The app finds version 2.0.0 in a feed on your own computer. The feed
offers no file, so the download fails with **Could not download the
update**. That is expected here.

## Rehearse a whole update

You can also try the download and the install, with two real builds and
a server on your own computer. If you sign your releases, sign both
builds here too.

1.  Copy your app’s folder, so that the test address does not end up in
    a release. Give the copy its own `app.name` in `_shinytauri.yml`,
    and its own `app.slug` and `installer.app_id` if you set those, so
    that it does not replace the real app. Set its `app.version` to
    `"1.0.0"`, set the two variables of the [quick start](#quick-start),
    and build:

    ``` r

    enable_auto_updates("my-app-test", provider = "generic",
                        url = "http://127.0.0.1:8080/",
                        pubkey = "~/.tauri/my-app.key.pub")
    export("my-app-test", "build-1.0.0")
    ```

2.  Install it from `build-1.0.0/tauri-app/dist`, as your users would.

3.  Set `app.version` to `"1.1.0"` in the copy’s `_shinytauri.yml`, and
    build again:

    ``` r

    export("my-app-test", "build-1.1.0")
    ```

4.  Serve the new files, from R or from Python:

    ``` r

    httpuv::runStaticServer("build-1.1.0/tauri-app/dist", port = 8080)
    ```

    ``` bash
    python3 -m http.server 8080 --bind 127.0.0.1 --directory build-1.1.0/tauri-app/dist
    ```

5.  Start the installed app, and choose **Download** and then
    **Restart**. Help \> About then shows 1.1.0.

Remove the test app afterwards. It goes on asking `127.0.0.1` for
updates.

## Publishing from CI

The [GitHub Actions
workflow](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/github-actions.md)
builds all systems for a tag such as `v1.1.0`, joins the `latest.json`
files, and creates the release. Add the private key’s text as the secret
`TAURI_SIGNING_PRIVATE_KEY` and its password as
`TAURI_SIGNING_PRIVATE_KEY_PASSWORD`.

## Turning updates off

``` r

disable_auto_updates("my-app")
```

This is for the next build. Copies that people have go on looking for
updates.

## When something fails

### The build stops

| You see | What to do |
|----|----|
| `Automatic updates need a key pair that signs them, and updates.pubkey is not set.` | Make the keys, and set the public one |
| `Automatic updates need the private key that signs them.` | Set `TAURI_SIGNING_PRIVATE_KEY` |
| `The private key in TAURI_SIGNING_PRIVATE_KEY cannot sign the updates.` | Check the password in `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` |
| `TAURI_SIGNING_PRIVATE_KEY and updates.pubkey are not a key pair.` | Use the private key that was made with the public key in `_shinytauri.yml`. Do not change the public key of an app that people have |
| `<file> holds a private update key, and the build would copy it into the app.` | Move the key out of the app’s folder |

### The app finds no update

The app’s log, under Help \> View Logs, holds a line for each step:
`Checking for updates...`, then `No updates available`,
`Update available: <version>`, or `AutoUpdater error: <reason>`.

1.  Open the address of `latest.json` in a browser:
    `https://github.com/<owner>/<repo>/releases/latest/download/latest.json`,
    or your own folder with `latest.json` at the end.
2.  Its `version` must be higher than that of the installed app. The app
    never goes back to a lower one.
3.  Its `platforms` must name the user’s system, such as
    `windows-x86_64`. If one is missing, the files were not joined.
4.  On GitHub the release must not be a draft or a prerelease.

### The app finds an update but does not download it

Open the `url` of the user’s system from `latest.json` in a browser. If
nothing is there, the tag does not fit the version, or a file was
renamed or left out.

## Next steps

- **[Building with GitHub
  Actions](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/github-actions.md)**:
  build, sign and publish every version.
- **[Code
  Signing](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/code-signing.md)**:
  let people install the first version without a warning.
- **[Configuration](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/configuration.html#updates)**:
  every key under `updates`.
