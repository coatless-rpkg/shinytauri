# Security Considerations

On a web server, your app can reach only what the server lets it. On
someone’s computer it can do what that person can do: read their files,
use the network, start programs. This guide says what shinytauri does
about that, and what stays with you.

| Part | Who takes care of it |
|----|----|
| The window, and what a page in it may do | shinytauri |
| The downloads of R, Python, Rust and Tauri | shinytauri |
| What your R or Python code does with its inputs and files | You |
| Passwords and tokens | You |
| Signing the app and its updates | You, with the settings that shinytauri has for them |

## The window and your app

A shinytauri app has two parts. A small program, written in Rust, opens
the window and starts R, Python or a container. The window shows your
app as a web page.

That page is treated as a page from the web. **It cannot call the
program.** It has no way to start a process, read a file or change a
setting on the computer, other than through your own R or Python code.
So a script that gets into your page, for example through a widget, can
do there what it could do in a browser.

Only the pages that come with shinytauri can talk to the program, and
only to say which button was pressed, such as Retry or Quit, and to show
the app’s state. These are the start and error screens, the list of apps
in a suite, and Resource Usage. They carry a content security policy
that lets them load nothing from outside the app.

Your own page gets no such policy, since shinytauri does not know what
your app loads. Scripts from other sites run in your page with
everything that the page can see. Put copies of them into the app’s
`www` folder where you can.

### Links

Links to other sites and `mailto:` addresses open in the user’s browser
or mail program, and the app stays in its window. Every other scheme,
such as `tel:`, `file:` or `myapp:`, is blocked, with a line in the log.

### Camera, microphone and location

On macOS and Windows, the system asks the user about the camera and the
microphone. On Linux such a request is refused without a question. Do
not count on the location outside Windows. While the window shows
anything other than your app, every request is refused.

A page that you embed in an `<iframe>` gets only what the `allow`
attribute of your frame names. Leave out what it does not need.

### Files that the app saves

A download from your app goes into the user’s Downloads folder, under a
plain file name. A page cannot choose another folder.

### Developer tools

An app has none, unless you build it with `menu.show_dev_tools: true`.
With them, anyone at the computer can read every value in the page and
run code in it. Do not give such an app to your users.

### One copy at a time

A second start of the app shows the window of the first and ends. So two
copies never write to the same files of the app.

### The Shiny server on the computer

With every strategy, the window reads your app from a server on
`127.0.0.1`. Other computers cannot reach that address. Programs on the
same computer can, and so can other people who are signed in to it,
while the app runs. Shiny asks for no password. On a computer that
several people use at once, such as a remote desktop server, do not
count on the app being private to one of them.

## Downloads

shinytauri downloads R, Python, Rust and the Tauri CLI, and checks each
file against its SHA-256 checksum. A file that does not match is
refused, and the message shows both checksums.

| Download | When | Without a published checksum |
|----|----|----|
| Portable R and Python for a build | `bundled` | Warns and goes on |
| Portable R and Python on the user’s computer | First start of an `auto-download` app | The app notes it in its log and goes on |
| The installer of Rust, `rustup-init` | [`install_rust()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/install_rust.md) | Stops |
| The Tauri CLI | The first build, or [`install_tauri_cli()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/install_tauri_cli.md) | Builds it from source with cargo |

An `auto-download` app gets the checksum when you build it. If it could
not be fetched then, the build warns: “Apps made from this build
download R without checking it.” Build again when the network is back.

The app downloads over `https://` only.

R and Python packages come from the repositories and indexes in your
settings, such as CRAN and PyPI. shinytauri does not check them further.

## Where your app still has to think

### Inputs are not to be trusted

A value from the page can be anything, whatever your inputs offer. Check
its type and range before you use it, with `req()` and `validate()` in
R, or `req()` in Python.

**Never build a command as one text.** Pass the program and its
arguments apart, so that no shell reads them:

``` r

# No: the shell runs whatever the file's name contains
system(paste("convert", input$file$name, "out.png"))

# Yes
processx::run("convert", c(input$file$datapath, "out.png"))
```

``` python
# No: the shell runs whatever the file's name contains
subprocess.run(f"convert {input.file()[0]['name']} out.png", shell=True)

# Yes
subprocess.run(["convert", input.file()[0]["datapath"], "out.png"], check=True)
```

### Files

[`readLines()`](https://rdrr.io/r/base/readLines.html) in R and
[`open()`](https://rdrr.io/r/base/connections.html) in Python reach
every file that the user can reach, their keys and documents included.
If a file name comes from an input, check that it lies in the folder
that you mean.

## Secrets and per-user credentials

**Put no password, token or key into the app.** Everyone who has the app
can read its files, and nothing in it is encrypted.

With every strategy but `shinylive`, the whole app folder goes into the
app, hidden files included. `shinylive` leaves out files whose name
starts with a dot, and takes all others. `.gitignore` makes no
difference to any of them. So keep files such as these out of the
folder:

    .env
    .Renviron
    credentials.json
    service-account-key.json

Values in `container.env` are written into the app too.

### What your code can see

A credential that belongs to one person has to come from their computer
when the app starts. What your code can see there depends on the
[strategy](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/runtime-strategies.md):

| Strategy | R | Python |
|----|----|----|
| `system`, `bundled`, `auto-download` | The environment the app was started with, and the user’s `~/.Renviron` | The environment the app was started with |
| `container` | Only `PORT`, `HOST` and `container.env` | The same |
| `shinylive` | Nothing from the computer | The same |

### Ways to give each user their own

- **Sign in with the browser.** Many data services offer it. R or Python
  runs on the user’s computer, so the driver can open their browser
  there. Nobody handles a token.
- **The system’s keychain.** The keyring package for
  [R](https://cran.r-project.org/package=keyring) or for
  [Python](https://pypi.org/project/keyring/) lets the app ask once and
  keep the answer in the macOS Keychain or the Windows Credential
  Manager.
- **`~/.Renviron`, for R apps.** Each user adds a line such as
  `WAREHOUSE_TOKEN=...`, and the app reads it with
  `Sys.getenv("WAREHOUSE_TOKEN")`. On Windows,
  `path.expand("~/.Renviron")` shows where the file belongs. A
  `.Renviron` in the app’s own folder is not read.
- **Environment variables.** On Windows, the variables of a user’s
  account reach apps from the Start menu. On macOS, an app that is
  opened from Finder or the Dock does not see what a shell file such as
  `~/.zshrc` sets.

For a Python app that uses python-dotenv, give `load_dotenv()` the path
of a file in the user’s home folder. Without one it searches inside the
installed app.

**Try it the way users start it.**
[`run_tauri_app()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/run_tauri_app.md)
and `export(run_after = TRUE)` give the app the environment of your R
session, with your own credentials in it. Open the installed app from
Finder or the Start menu, if you can from another account.

## Strategies compared

### `shinylive`

Your code runs inside the web view, with WebR or Pyodide. It cannot
start programs or read the computer’s files. This is the closest of the
five.

Everything in the app is in the page, so a user can read your code and
data.

### `system`, `bundled` and `auto-download`

R or Python runs as a normal program of the user, and nothing holds it
back. What protects the user is the care in your code.

### `container`

Docker or Podman keeps your code apart from the rest of the computer:

- **Files.** The container sees a copy of your app at `/app`, which it
  may change, and the folders that `container.volumes` names. Add `:ro`
  to a volume that it needs only to read.
- **Network.** The app’s port is open on `127.0.0.1` only. With a Docker
  on Linux older than version 28, other computers on the local network
  can reach it. From inside, the container can reach the network and the
  internet.
- **The user inside is root.** The images that shinytauri makes set no
  other user. Use an image of your own with a `USER` line if that
  matters to you.
- **Docker’s service runs as root on Linux.** Whoever may use Docker
  there can take over the computer. Podman runs without root by default.

A container is a fence, not a safe. See [Container
Strategy](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/container-strategy.md).

## Distribution

**Sign the app.** The signature tells the system who made it and that
nobody has changed it. See [Code
Signing](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/code-signing.md).

**Guard the update key.** An installed app takes only updates that are
signed with your private key, so whoever has the key can send code to
all your users. shinytauri refuses to make the key in your app’s folder
or in a git repository that does not ignore it, and a build stops when
it finds a key among the app’s files. See [Automatic
Updates](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/auto-updates.html#the-signing-key).

**Use `https://`** for the address of your updates. The signature
protects the files, but over `http://` anyone on the network can hide a
new version from your users.

## Keep the app up to date

- **Tauri.** Its newest minor version is the one that gets fixes. When
  you build with one that is too far behind, shinytauri warns. Update
  shinytauri, or set `dependencies.tauri.version`, and build again. The
  check asks crates.io and says nothing when you are offline.
- **The web view.** On macOS and Windows it belongs to the system and is
  updated there. So it is for a Linux `deb` or `rpm`. An AppImage holds
  its own copy, which is as old as your build.
- **R, Python and their packages.** A `bundled` app keeps the ones that
  it was built with.

So build and release again from time to time, even when your own code
has not changed. [Automatic
updates](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/auto-updates.md)
bring the new version to your users.

## Before you release

No credentials in the app’s folder or in `container.env`

`menu.show_dev_tools` is off

Inputs are checked, and no command is built as one text

The app is signed

The update key has a copy in a safe place, and updates come over
`https://`

## Next steps

- **[Code
  Signing](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/code-signing.md)**:
  certificates for macOS and Windows.
- **[Automatic
  Updates](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/auto-updates.md)**:
  the key pair, and how to publish.
- **[Runtime
  Strategies](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/runtime-strategies.md)**:
  what each strategy puts into the app.
- **[Configuration
  Guide](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/configuration.md)**:
  every setting in `_shinytauri.yml`.
