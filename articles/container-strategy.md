# Container Strategy

A container holds your app, its runtime, and every system library it
needs. The app’s window shows the Shiny server that runs inside that
container. The user installs Docker or Podman; you provide an image.

![Three lines connect the computer to the container. The app's window
reaches Shiny on port 3838 through any free port on 127.0.0.1. A copy of
your app in ~/.shinytauri/containers appears as /app. Folders you allow
with container.volumes appear under the names you choose, such as /data.
Linux and R or Python come from the
image.](../reference/figures/container-anatomy.svg)![Three lines connect
the computer to the container. The app's window reaches Shiny on port
3838 through any free port on 127.0.0.1. A copy of your app in
~/.shinytauri/containers appears as /app. Folders you allow with
container.volumes appear under the names you choose, such as /data.
Linux and R or Python come from the
image.](../reference/figures/container-anatomy-dark.svg)

What passes between the computer and the container.

## When to reach for a container

Pick the container strategy when any of these are true:

- Your app leans on **heavy system libraries** (GDAL, PROJ, database
  drivers, C toolchains) that are painful to bundle portably.
- **Reproducibility** is the point. The image pins every layer, OS up.
- Your team **already builds with Docker** and you want the desktop and
  server to share an environment.
- You are distributing to a **known audience** (internal users, a lab, a
  team) who can install a container engine.

For apps with only R or Python packages and no system extras, use
`auto-download` or `bundled`. Those ask nothing of the user.

## Prerequisites

The end user needs one of:

- **Docker Desktop**: <https://docs.docker.com/get-started/get-docker/>
- **[Colima](https://github.com/abiosoft/colima)** (macOS, free Docker
  drop-in without the Desktop subscription)
- **Podman**: <https://podman.io/getting-started/installation>

The engine has to be running when the app starts. The engine is set from
your `_shinytauri.yml` config (default: `docker`). Podman users must set
`engine: "podman"` explicitly.

On the build machine a container engine is optional. If present,
shinytauri confirms the daemon is reachable. If absent, it warns and
keeps going: the image is built or pulled on the user’s machine at first
launch.

## The launch flow

When a user opens the app, it finds the engine, makes sure that the
image is there, starts the container and shows your app:

![A line from Open the app, whose window shows the progress, to Your
app. Stops: find the engine, Docker or Podman; a side track that builds
or pulls the image if it is missing or out of date; start the container
with a copy of your app; wait for Shiny, 3 minutes at most. Quitting the
app removes the
container.](../reference/figures/container-launch-flow.svg)![A line from
Open the app, whose window shows the progress, to Your app. Stops: find
the engine, Docker or Podman; a side track that builds or pulls the
image if it is missing or out of date; start the container with a copy
of your app; wait for Shiny, 3 minutes at most. Quitting the app removes
the container.](../reference/figures/container-launch-flow-dark.svg)

The start of a container app. The image is built or pulled only when it
is missing or out of date.

Step by step:

1.  **The window opens** and shows the startup screen.
2.  The app **finds the engine** that `container.engine` names (default
    `docker`), by its program, which it looks for on the `PATH` and, on
    macOS, in the usual places for Docker Desktop, Rancher Desktop,
    Homebrew and Podman. Then it **finds the engine’s socket**. For
    Docker that is the host `docker context inspect` names; failing
    that, named pipes on Windows, or on macOS and Linux the first of
    `DOCKER_HOST`, `/var/run/docker.sock`, `~/.docker/run/docker.sock`
    and `~/.colima/docker.sock` that exists. For Podman it is the socket
    of the Podman machine, or Podman’s default connection.
3.  It **checks that the engine answers**, and removes containers that
    an earlier run of the app left behind. Docker must run Linux
    containers: Docker Desktop in Windows containers mode ends the start
    with a message that says so.
4.  It **makes the image available**. An app with `container.image` set
    **pulls it from a registry**, at each launch while `pull_on_start`
    is true. Otherwise the app **builds its own image** from the
    Dockerfile inside it, the first time it opens and again after an
    update that changes that Dockerfile or the entrypoint beside it.
    That is the slow part. The window names the step or the package
    being installed, and the engine’s own output goes to the app’s log.
5.  It **copies the app** to `~/.shinytauri/containers/<slug>/` on the
    user’s computer, unless the copy for this version is already there.
    `docker run -d --rm` then starts the container with that copy
    mounted at `/app`, and with the server’s port published on
    `127.0.0.1` at a port that the engine picks.
6.  The app **reads that port** and **polls** the Shiny server until it
    answers, for up to `lifecycle.startup_timeout` milliseconds (3
    minutes by default). A container that stops before then, as when the
    app fails to load, is reported at once, with the last lines of its
    log.
7.  The window loads `http://127.0.0.1:<port>`.
8.  On quit, the container is stopped and removed. It runs with `--rm`,
    so the engine also removes it when it stops on its own.

## Configuration

Set `runtime_strategy: container` in `_shinytauri.yml`:

``` yaml
app:
  name: "My Containerized App"
  slug: "my-containerized-app"
  version: "1.0.0"

build:
  type: "r-shiny"
  runtime_strategy: "container"

container:
  engine: "docker"         # "docker" or "podman"
  image: null              # null = use embedded Dockerfile
  tag: null                # null = the R or Python version
  pull_on_start: true
  volumes: {}              # extra host:container volume mounts
  env: {}                  # extra environment variables

server:
  port: 3838           # the port inside the container
```

`image: null` (the default) puts the built-in Dockerfile in the app. At
first launch the app builds an image of its own from it on the user’s
computer, named after the app’s slug and tagged with `container.tag`,
which defaults to the R or Python version:
`shinytauri/my-containerized-app:4.6.2`, for example. Two apps share an
image only when they have the same slug, so give each app a slug of its
own. The image is labelled with the hash of its Dockerfile, whose last
line names the hash of the entrypoint beside it, and the Dockerfile
lists the app’s packages, so when an update of the app changes them, the
next launch builds the image again under the same name. If that build
fails, for example offline, the app starts from the image it built
before and writes the error to its log. If the app then fails to start,
the error screen shows the build error as well. Set `image` to a
registry reference like `ghcr.io/myorg/myapp` to pull instead.

Images left behind take space on the user’s computer, 1 to 2 GB each. An
app with an empty slug uses the language’s name, such as
`shinytauri/r-shiny:4.6.2`. Each rebuild also leaves the previous image
behind, without a name. To list the images that shinytauri apps have
built and remove the ones no app needs:

``` bash
docker image ls 'shinytauri/*'
docker image rm shinytauri/r-shiny:4.6.2
docker image prune
```

`docker image prune` removes the images that have no name. With Podman,
run the same commands with `podman` in place of `docker`.

## Where the image comes from

There are three paths. The first two are generated automatically; the
third is for when you need more than the built-ins offer.

![Three lines lead to the container. An R app with image: null is built
on rocker/r-ver when the app first opens. A Python app with image: null
is built on python:3.14-slim when the app first opens. Your own image,
such as ghcr.io/org/app, is pulled from your registry when the app
opens.](../reference/figures/container-image-sources.svg)![Three lines
lead to the container. An R app with image: null is built on
rocker/r-ver when the app first opens. A Python app with image: null is
built on python:3.14-slim when the app first opens. Your own image, such
as ghcr.io/org/app, is pulled from your registry when the app
opens.](../reference/figures/container-image-sources-dark.svg)

Where the image comes from, for an R app, a Python app and an image of
your own.

### Built-in R image

The built-in R Dockerfile is based on
[`rocker/r-ver`](https://github.com/rocker-org/rocker-versioned2),
tagged to the resolved R version (for example, `rocker/r-ver:4.6.1`).
This image pre-wires the [Posit Public Package
Manager](https://packagemanager.posit.co/) binary repository, so
[`install.packages()`](https://rdrr.io/r/utils/install.packages.html)
retrieves pre-compiled binaries without needing a C compiler in the
image.

The base image tag tracks `dependencies.r.version` from
`_shinytauri.yml`. Leave it `null` to use the newest R, with the version
built into shinytauri as the offline fallback; set it to `"4.6.1"` (or
any version string) to use the same R on every build.

``` r

export(
  appdir = "path/to/my-r-app",
  destdir = "path/to/output",
  app_name = "My R App",
  app_type = "r-shiny",
  runtime_strategy = "container"
)
```

The exact Dockerfile that the package includes, read live from
`inst/dockerfiles/r-shiny/Dockerfile`:

``` dockerfile
# R + Shiny image for the shinytauri container strategy.
# rocker/r-ver pins an exact R version and pre-wires P3M binaries, so
# install.packages() pulls precompiled binaries. System libraries those
# binaries need are added by the build (via the Posit Package Manager
# system-requirements API).
ARG R_VERSION=latest
FROM rocker/r-ver:${R_VERSION}

ENV DEBIAN_FRONTEND=noninteractive

RUN R -e "install.packages('shiny')"

WORKDIR /app

COPY entrypoint.sh /entrypoint.sh
RUN chmod +x /entrypoint.sh

EXPOSE 3838

ENTRYPOINT ["/entrypoint.sh"]
```

The Dockerfile exposes `ARG R_VERSION` so you can override the R version
at build time without editing the file:

``` sh
docker build --build-arg R_VERSION=4.5.1 -t myapp:4.5.1 dockerfiles/
```

shinytauri rewrites the `ARG R_VERSION` default to the resolved version
when it copies the Dockerfile into the build, so the built image tag and
the `FROM` line stay in sync.

The image’s `ENTRYPOINT` is the bundled `entrypoint.sh`. It honors
`PORT` and `HOST` env vars (defaulting to `3838` / `0.0.0.0`) and
launches the app via `Rscript`. R package dependencies are installed in
the image at build time via
[`install.packages()`](https://rdrr.io/r/utils/install.packages.html)
using the P3M binary repository. Bioconductor packages come from Posit
Package Manager too, which has ready-made Linux builds of Bioconductor’s
software packages, from the release that goes with the image’s R. System
libraries (detected automatically via the Posit Package Manager
system-requirements service, for Bioconductor packages as well, and for
the Ubuntu release that the image’s R is built on) are also installed as
apt packages at build time.

``` bash
#!/bin/bash
set -e

PORT=${PORT:-3838}
HOST=${HOST:-0.0.0.0}

echo "Starting Shiny app on $HOST:$PORT..."
exec Rscript --vanilla -e ".libPaths(c('/usr/local/lib/R/site-library', '/usr/lib/R/site-library', '/usr/lib/R/library')); shiny::runApp('/app', port = ${PORT}, host = '${HOST}', launch.browser = FALSE)"
```

### Built-in Python image

The built-in Python Dockerfile uses `python:<major.minor>-slim` (for
example, `python:3.14-slim`), tagged to the major.minor portion of the
resolved Python version. The base image tracks
`dependencies.python.version` from `_shinytauri.yml`.

The Dockerfile exposes `ARG PY_VERSION` so you can build with a
different Python minor version:

``` sh
docker build --build-arg PY_VERSION=3.12 -t myapp:3.12 dockerfiles/
```

shinytauri rewrites the `ARG PY_VERSION` default to the configured
major.minor value when it copies the Dockerfile into the build.

``` r

export(
  appdir = "path/to/my-py-app",
  destdir = "path/to/output",
  app_name = "My Python App",
  app_type = "py-shiny",
  runtime_strategy = "container"
)
```

Read live from `inst/dockerfiles/py-shiny/Dockerfile`:

``` dockerfile
# Python + Shiny image for the shinytauri container strategy.
ARG PY_VERSION=3.14
FROM python:${PY_VERSION}-slim

ENV DEBIAN_FRONTEND=noninteractive

RUN pip install --no-cache-dir shiny

WORKDIR /app

COPY entrypoint.sh /entrypoint.sh
RUN chmod +x /entrypoint.sh

EXPOSE 3838

ENTRYPOINT ["/entrypoint.sh"]
```

The `ENTRYPOINT` is `entrypoint.sh`. Unlike the R image, it installs
Python packages listed in `/app/dependencies.json` at startup using
`pip --only-binary :all:`, then launches the Shiny server:

``` bash
#!/bin/bash
set -e

PORT=${PORT:-3838}
HOST=${HOST:-0.0.0.0}

# Install dependencies from manifest if present
if [ -f /app/dependencies.json ]; then
  echo "Installing Python package dependencies..."
  python3 -c "
import json
with open('/app/dependencies.json') as f:
    deps = json.load(f)
pkgs = deps.get('requirements') or deps.get('packages')
if pkgs:
    import subprocess
    urls = deps.get('index_urls') or ['https://pypi.org/simple']
    index_args = ['-i', urls[0]]
    for url in urls[1:]:
        index_args += ['--extra-index-url', url]
    subprocess.run(['pip', 'install', '--only-binary', ':all:'] + index_args + pkgs, check=True)
"
fi

echo "Starting Shiny app on $HOST:$PORT..."
exec python3 -m shiny run --port "$PORT" --host "$HOST" --app-dir /app --no-dev-mode app:app
```

### System dependencies in the image

When `runtime_strategy` is `"container"`, shinytauri installs both
R/Python packages and their system dependencies into the image at build
time. This means the container starts fast (no compile-or-install step
at launch) and works offline after the first build.

**For R apps**, shinytauri queries the Posit Package Manager
system-requirements service to automatically detect the apt packages
that your R packages need (for example, `libgdal-dev` for `sf`,
`libcurl4-openssl-dev` for `curl`). Those are added to the Dockerfile as
an `apt-get install` layer alongside the
[`install.packages()`](https://rdrr.io/r/utils/install.packages.html)
call. Use `dependencies.system_packages` in `_shinytauri.yml` to add
anything the auto-detection misses.

**For Python apps**, system-requirement auto-detection is not performed.
Use `dependencies.system_packages` to list any C-level build
dependencies your Python packages need.

Both paths emit a Dockerfile layer like:

``` dockerfile
RUN apt-get update && apt-get install -y --no-install-recommends \
    libgdal-dev libproj-dev \
    && rm -rf /var/lib/apt/lists/*
```

Configure additional system packages in `_shinytauri.yml`:

``` yaml
dependencies:
  r:
    version: null
  system_packages:
    - libgdal-dev
    - libproj-dev
    - libpq-dev
```

### Registry image

For dependencies that go beyond what the built-ins offer (heavy system
libraries like GDAL or PROJ, custom Python ML stacks, database drivers),
build your own image, publish it to a registry, and point shinytauri at
the reference:

``` yaml
container:
  image: "ghcr.io/myorg/myapp"
  tag: "v1.2.0"
  pull_on_start: true
```

Any OCI registry works: GHCR, Docker Hub, ECR, or an internal registry
the user’s machine can reach. shinytauri skips Dockerfile generation
entirely and just pulls + runs.

Your published image has four obligations:

1.  **Mount point at `/app`.** shinytauri mounts its copy of your app at
    `/app`, over anything your image holds there. Set `WORKDIR /app` in
    your Dockerfile, read app files from there, and keep nothing of your
    own in that folder.
2.  **Serve on `$HOST:$PORT`.** shinytauri sets `PORT` to `server.port`
    (default `3838`) and `HOST` to `0.0.0.0`. Your server command must
    honor both env vars.
3.  **The port.** The app publishes the port in `PORT` by itself, so
    `EXPOSE` is optional.
4.  **Pass-through config.** Any `container.env` entries in
    `_shinytauri.yml` are forwarded as `-e` flags to `docker run`; any
    `container.volumes` entries are forwarded as `-v` flags. Your image
    receives them automatically and does not need to include them.

A reference R image with spatial libraries:

``` dockerfile
FROM rocker/r2u:24.04
RUN apt-get update && apt-get install -y --no-install-recommends \
    r-cran-shiny r-cran-sf r-cran-terra libgdal-dev libproj-dev \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /app
EXPOSE 3838
CMD ["Rscript", "--vanilla", "-e", \
     "shiny::runApp('/app', port=as.integer(Sys.getenv('PORT',3838)), host=Sys.getenv('HOST','0.0.0.0'), launch.browser=FALSE)"]
```

A reference Python image with ML dependencies:

``` dockerfile
FROM python:3.12-slim
RUN pip install --no-cache-dir shiny pandas scikit-learn
WORKDIR /app
EXPOSE 3838
CMD ["sh", "-c", "python3 -m shiny run --port ${PORT:-3838} --host ${HOST:-0.0.0.0} --app-dir /app --no-dev-mode"]
```

Build, push to your registry, and reference it from `_shinytauri.yml`.
The user’s machine pulls it at every launch while `pull_on_start` is
true, which is quick when the image has not changed, and uses the copy
it already has when the pull fails.

## Passing volumes and env vars

Extra mounts and variables from the config are forwarded as `-v` and
`-e` flags to `docker run`.

``` yaml
container:
  engine: "docker"
  volumes:
    "/path/to/data": "/data"
    "/path/to/models": "/models"
  env:
    SHINY_LOG_LEVEL: "debug"
    DATABASE_URL: "postgresql://localhost:5432/mydb"
```

The host side of a volume is a full path (`~` stands for the user’s home
folder) or the name of a volume. The app refuses to start when it climbs
out of its folder with `..`, holds a `:` or `,`, or is a disk’s root,
the user’s home folder or a folder above it, a system folder such as
`/etc` or `/usr`, shinytauri’s own folder, or the engine’s socket. The
container side is a full path that is not `/` or `/app`, with an
optional `:ro` or `:rw`.

These values are written into the built app and are the same for every
user, so keep passwords and tokens out of them; see [Secrets and
per-user
credentials](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/security.html#secrets-and-per-user-credentials).

## Verifying the engine

Check what shinytauri sees on this machine:

``` r

sitrep_tauri_system()
```

The report lists each of Docker and Podman that it finds on the `PATH`,
and whether its engine runs: it asks Docker for its server version and
runs `podman info`, and waits at most 10 seconds for each. A missing or
stopped engine is not counted as an issue, since only the container
strategy needs one. On Linux it warns about a Docker older than version
28, which lets other machines on the local network reach ports that the
app publishes.

## Limitations

For the security side (volumes, root, escapes), see [Security
Considerations](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/security.html#container-strategy-security).

**Your users need a container engine.** That puts containers out of
reach for the casual download-and-launch crowd. For a broader audience,
reach for `bundled` or `auto-download`. Those ask nothing of the host.

**First launch is slow.** Pulling or building a fresh image takes a
minute or two. Every launch after that is seconds, since the image is
cached. An update that changes the app’s packages builds the image again
at its next launch.

**Docker inside another VM is touchy.** Docker Desktop running under
Parallels or VMware on macOS sometimes refuses to cooperate, and rarely
says why. Native Podman on the host is the usual escape hatch.

**The daemon must be running first.** If Docker Desktop is off, the app
surfaces a lifecycle error asking the user to start it. shinytauri
cannot start the daemon on their behalf.

**Docker must run Linux containers.** On Windows, Docker Desktop in
Windows containers mode makes the app stop at start with a message that
asks the user to switch.

**Old Docker on Linux.** A Docker older than version 28 lets other
machines on the local network reach the port that the app publishes on
`127.0.0.1`. The app writes a warning line to its log and goes on.

## Platform notes

**Docker Desktop is paid at scale.** Larger organizations need a
subscription. [Podman](https://podman.io/) is a free, daemonless
drop-in, but Podman users must set `engine: "podman"` explicitly in
`_shinytauri.yml`. The default engine is `docker`; leaving it unchanged
will fail on a Podman-only machine.

**Architecture matching.** shinytauri pulls or builds for the host’s
CPU: `linux/arm64` on an ARM computer such as an Apple Silicon Mac,
`linux/amd64` elsewhere. That keeps Apple Silicon off the Rosetta
emulation path and the performance tax it carries.

**Colima on macOS.** [Colima](https://github.com/abiosoft/colima) is a
Docker drop-in, not a third engine: same `docker` CLI, daemon hosted in
a Lima VM rather than Docker Desktop. Keep `engine: "docker"` in your
config; shinytauri finds the socket at `~/.colima/docker.sock`
automatically.
