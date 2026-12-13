#' Name the entrypoint's hash in the Dockerfile
#'
#' Appends `# shinytauri: entrypoint.sh sha256 <hash>` as the last line of
#' `<dockerfile_dir>/Dockerfile`, where `<hash>` is the SHA-256 of
#' `<dockerfile_dir>/entrypoint.sh` in lowercase hex. The wrapper labels the
#' image with the Dockerfile's hash, and the image holds a copy of
#' `entrypoint.sh`, so this line makes a changed entrypoint give a new image.
#' A comment adds no image layer. A Dockerfile that does not end with a
#' newline gets one before the line.
#'
#' @param dockerfile_dir Character. The folder that holds `Dockerfile` and
#'   `entrypoint.sh`, such as `<project>/resources/dockerfiles`.
#' @return The line, invisibly.
#' @keywords internal
write_entrypoint_hash <- function(dockerfile_dir) {
  dockerfile <- fs::path(dockerfile_dir, "Dockerfile")
  hash <- unname(tools::sha256sum(fs::path(dockerfile_dir, "entrypoint.sh")))
  line <- paste("# shinytauri: entrypoint.sh sha256", hash)
  writeLines(c(readLines(dockerfile, warn = FALSE), line), dockerfile)
  invisible(line)
}

# --- The container settings checks ---
#
# The build refuses what it can judge without the user's machine. The wrapper
# checks the same settings again at launch, where the home folder and the
# engine's socket are known.

# The patterns matched with `perl = TRUE` end in `\z`, not `$`: in PCRE, `$`
# also matches before a final newline, so "v1\n" (YAML's `tag: |`) would pass
# as "v1". `\z` matches only at the end of the text, as the wrapper's
# matchers read these patterns.

# The image reference grammar of distribution/reference: an optional
# domain with an optional port, lowercase path parts joined by `/`, an
# optional tag and an optional sha256 digest.
CONTAINER_IMAGE_PATTERN <- "^(?:[A-Za-z0-9](?:[A-Za-z0-9-]*[A-Za-z0-9])?(?:\\.[A-Za-z0-9](?:[A-Za-z0-9-]*[A-Za-z0-9])?)*(?::[0-9]+)?/)?[a-z0-9]+(?:(?:[._]|__|-+)[a-z0-9]+)*(?:/[a-z0-9]+(?:(?:[._]|__|-+)[a-z0-9]+)*)*(?::[A-Za-z0-9_][A-Za-z0-9_.-]{0,127})?(?:@sha256:[0-9a-f]{64})?\\z"

# An image name, before its tag and digest, holds at most 255 characters. The
# app's own image is `shinytauri/<slug>`, which leaves 244 for the slug.
CONTAINER_IMAGE_NAME_MAX <- 255L
CONTAINER_SLUG_MAX <- 244L

CONTAINER_TAG_PATTERN <- "^[A-Za-z0-9_][A-Za-z0-9_.-]{0,127}\\z"

CONTAINER_ENV_NAME_PATTERN <- "^[A-Za-z_][A-Za-z0-9_]*\\z"

# The entrypoint pastes these into R code, so the app cannot set them.
CONTAINER_RESERVED_ENV <- c("PORT", "HOST")

# The container side of a volume: an absolute path with an optional last
# `:ro` or `:rw`.
CONTAINER_PATH_PATTERN <- "^/[^:,]*(:(ro|rw))?\\z"

# Docker's volume-name rule: a host side that matches it is a named volume.
CONTAINER_NAMED_VOLUME_PATTERN <- "^[A-Za-z0-9][A-Za-z0-9_.-]+$"

# The reasons a host side is refused, as the wrapper gives them.
CONTAINER_VOLUME_REASONS <- c(
  climbs = "it climbs out of its folder with `..`",
  separator = "it holds a `:` or `,`",
  relative = "it is not a full path",
  root = "it is the root of a disk",
  home = "it is your home folder or a folder above it",
  shinytauri = "it holds shinytauri's runtimes and libraries",
  system = "it is a system folder",
  engine = "it gives access to the container engine"
)

# Folders refused with everything inside them, each with the folders inside
# it that stay allowed. `/run/media` holds removable disks on
# Fedora; Fedora Atomic keeps homes and more under `/var`; `/var/folders`
# holds the macOS temp folders.
CONTAINER_SYSTEM_FOLDERS <- list(
  "/bin" = character(),
  "/boot" = character(),
  "/dev" = character(),
  "/etc" = character(),
  "/lib" = character(),
  "/lib32" = character(),
  "/lib64" = character(),
  "/proc" = character(),
  "/root" = character(),
  "/run" = "/run/media",
  "/sbin" = character(),
  "/sys" = character(),
  "/usr" = character(),
  "/var" = c("/var/folders", "/var/home", "/var/mnt", "/var/srv", "/var/opt"),
  "/System" = character(),
  "/Library" = character(),
  "/private/etc" = character(),
  "/private/var" = "/private/var/folders",
  "C:/Windows" = character(),
  "C:/Program Files" = character(),
  "C:/Program Files (x86)" = character(),
  "C:/ProgramData" = character()
)

#' Check the container settings before a build
#'
#' Stops on the first problem [container_settings_problems()] finds in
#' `config$container`, so a build with an image name the engine would refuse,
#' or a volume that would hand the container the user's files or the engine,
#' fails before anything is built. The wrapper repeats these checks at
#' launch, where the home folder and the engine's socket are known.
#'
#' @param config List. The app's configuration.
#' @param app_slug Character. The app's slug, which names the app's own image
#'   when `container.image` is not set.
#' @param call The environment the error names as its call.
#' @return `TRUE`, invisibly, when every setting passes. Otherwise an error of
#'   the problem's class: `shinytauri_invalid_container_image`,
#'   `shinytauri_invalid_container_tag`, `shinytauri_invalid_container_env` or
#'   `shinytauri_unsafe_container_volume`.
#' @keywords internal
check_container_settings <- function(config, app_slug,
                                     call = rlang::caller_env()) {
  container <- config[["container"]]
  problems <- container_settings_problems(
    image = container[["image"]],
    tag = container[["tag"]],
    volumes = container[["volumes"]],
    env = container[["env"]],
    app_slug = app_slug
  )
  if (length(problems) > 0L) {
    p <- problems[[1]]
    cli::cli_abort(p$message, class = p$class, call = call, .envir = p$env)
  }
  invisible(TRUE)
}

#' List the problems in the container settings
#'
#' Checks, in this order:
#' * `image`, when set: a valid image reference whose name, before the tag
#'   and digest, holds at most 255 characters. With no image, the app builds
#'   `shinytauri/<app_slug>`, so the slug may hold at most 244 characters.
#' * `tag`, when set: a letter, digit or underscore, then at most 127
#'   letters, digits, underscores, dots or dashes.
#' * `env`, when set: a map whose names are variable names other than `PORT`
#'   and `HOST`, each with one text, number or logical value.
#' * `volumes`, when set: a map of host sides to container paths. A
#'   container path is absolute, may end in `:ro` or `:rw`, and is not `/` or
#'   `/app`. A host side is a named volume or a full path (`~` and `~/` count
#'   as the home folder) with no `..` part, no `,`, and no `:` but a drive's;
#'   it is not a disk's root, the home folder or a folder above it,
#'   `~/.shinytauri`, a system folder, or a way to reach the container engine.
#'   Paths on a drive match in any case and with either slash.
#'
#' An empty `image` or `tag` counts as unset, as the wrapper reads it.
#'
#' @param image,tag The `container.image` and `container.tag` settings, or
#'   `NULL`.
#' @param volumes,env The `container.volumes` and `container.env` settings,
#'   or `NULL`.
#' @param app_slug Character or `NULL`. The app's slug.
#' @return A list with one entry per problem, empty when every setting
#'   passes. Each entry is a list of `class`, the error class; `message`, a
#'   character vector for [cli::cli_abort()]; and `env`, the environment that
#'   holds the values `message` names, to pass as `.envir`.
#' @keywords internal
container_settings_problems <- function(image, tag, volumes, env, app_slug) {
  unname(c(
    container_image_problems(image, app_slug),
    container_tag_problems(tag),
    container_env_problems(env),
    container_volume_problems(volumes)
  ))
}

# One problem: its class, its cli message, and the values the message names.
problem <- function(class, message, ...) {
  list(class = class, message = message, env = rlang::env(...))
}

# The wrapper reads an empty text as unset.
is_unset_setting <- function(x) is.null(x) || identical(x, "")

# A map from YAML or JSON: a list whose members all have names. `[]` and
# `{}` give empty lists, which pass.
is_settings_map <- function(x) {
  is.list(x) && (length(x) == 0L || is_named_list(x))
}

container_image_problems <- function(image, app_slug) {
  class <- "shinytauri_invalid_container_image"
  if (is_unset_setting(image)) {
    if (rlang::is_string(app_slug) && nchar(app_slug) > CONTAINER_SLUG_MAX) {
      return(list(problem(class, c(
        "App slug {.val {slug}} is too long to name a container image.",
        "i" = "Use a slug of at most 244 characters, or set {.field container.image}."
      ), slug = app_slug)))
    }
    return(list())
  }
  if (rlang::is_string(image) &&
      grepl(CONTAINER_IMAGE_PATTERN, image, perl = TRUE) &&
      nchar(image_name_part(image)) <= CONTAINER_IMAGE_NAME_MAX) {
    return(list())
  }
  list(problem(class, c(
    "`container.image` {.val {image}} is not a valid image name.",
    "i" = "Use a name such as {.val rocker/shiny:4.6.2} or {.val ghcr.io/owner/app@sha256:<64 hex>}."
  ), image = image))
}

# The image's name: the reference without its digest and without a tag
# after its last `/`, so a registry port such as `localhost:5000/` stays.
image_name_part <- function(image) {
  sub(":[^/]*$", "", sub("@.*$", "", image))
}

container_tag_problems <- function(tag) {
  if (is_unset_setting(tag) ||
      (rlang::is_string(tag) && grepl(CONTAINER_TAG_PATTERN, tag, perl = TRUE))) {
    return(list())
  }
  list(problem("shinytauri_invalid_container_tag", c(
    "`container.tag` {.val {tag}} is not a valid image tag.",
    "i" = "A tag starts with a letter, digit or underscore and holds at most 128 letters, digits, underscores, dots or dashes."
  ), tag = tag))
}

container_env_problems <- function(env) {
  if (is.null(env)) {
    return(list())
  }
  if (!is_settings_map(env)) {
    return(list(problem(
      "shinytauri_invalid_container_env",
      "`container.env` must be a map of names to values."
    )))
  }
  Filter(Negate(is.null), Map(container_env_problem, names(env), env))
}

container_env_problem <- function(name, value) {
  class <- "shinytauri_invalid_container_env"
  if (!grepl(CONTAINER_ENV_NAME_PATTERN, name, perl = TRUE)) {
    return(problem(class, "`container.env` name {.val {name}} is not a valid variable name.", name = name))
  }
  if (name %in% CONTAINER_RESERVED_ENV) {
    return(problem(class, "`container.env` cannot set {.val {name}}: shinytauri sets it.", name = name))
  }
  # The wrapper turns a number or a logical into text.
  if (!((is.character(value) || is.numeric(value) || is.logical(value)) &&
        length(value) == 1L && !is.na(value))) {
    return(problem(class, "`container.env` {.val {name}} must be one text, number or true/false.", name = name))
  }
  NULL
}

container_volume_problems <- function(volumes) {
  if (is.null(volumes)) {
    return(list())
  }
  if (!is_settings_map(volumes) ||
      !all(vapply(volumes, rlang::is_string, logical(1)))) {
    return(list(problem(
      "shinytauri_unsafe_container_volume",
      "`container.volumes` must be a map of host paths to container paths."
    )))
  }
  Filter(Negate(is.null), Map(container_volume_problem, names(volumes), volumes))
}

container_volume_problem <- function(host, container) {
  class <- "shinytauri_unsafe_container_volume"
  if (!is_container_path(container)) {
    return(problem(
      class,
      "Invalid container path {.val {container}} for {.path {host}}.",
      container = container,
      host = host
    ))
  }
  reason <- host_side_refusal(host)
  if (is.null(reason)) {
    return(NULL)
  }
  problem(class, c(
    "Refusing to mount {.path {host}} into the container: {reason}.",
    "i" = "Mount a folder of the app's own, such as {.path ~/my-app-data}."
  ), host = host, reason = reason)
}

# An absolute path, with an optional last `:ro` or `:rw`, that is
# not `/` or `/app`. A path under `/app` mounts on top of the app.
is_container_path <- function(container) {
  if (!grepl(CONTAINER_PATH_PATTERN, container, perl = TRUE)) {
    return(FALSE)
  }
  path <- gsub("/+", "/", sub(":(ro|rw)$", "", container))
  path <- sub("(.)/$", "\\1", path)
  !path %in% c("/", "/app")
}

# The wrapper's host-side rules, as far as the build machine can judge them:
# the reason a host side is refused, or NULL when it passes.
host_side_refusal <- function(host) {
  reasons <- CONTAINER_VOLUME_REASONS
  if (".." %in% strsplit(host, "[/\\\\]")[[1]]) {
    return(reasons[["climbs"]])
  }
  # The engine splits `-v` on every `:` but a drive letter's.
  if (grepl("[:,]", sub("^[A-Za-z]:[\\\\/]", "", host))) {
    return(reasons[["separator"]])
  }
  if (grepl(CONTAINER_NAMED_VOLUME_PATTERN, host)) {
    return(NULL)
  }
  if (!grepl("^(/|[A-Za-z]:[\\\\/]|~(/|$))", host)) {
    return(reasons[["relative"]])
  }

  # The first rule that matches gives the reason, as in the wrapper, so
  # `/var/run/docker.sock` is a system folder before it is a socket.
  parts <- host_path_parts(host)
  kind <- if (length(parts) == 1L && parts != "~") {
    "root"
  } else if (path_is_one_of(parts, c("~", "/home", "/var/home", "/Users", "C:/Users"))) {
    "home"
  } else if (path_is_one_of(parts, c("~/.docker", "~/.docker/run", "~/.colima"))) {
    "engine"
  } else if (path_is_one_of(parts, "/private")) {
    "system"
  } else if (path_is_within(parts, "~/.shinytauri")) {
    "shinytauri"
  } else if (is_system_folder(parts)) {
    "system"
  } else if (endsWith(parts[[length(parts)]], ".sock") ||
             startsWith(tolower(gsub("\\", "/", host, fixed = TRUE)), "//./pipe/")) {
    "engine"
  }
  if (is.null(kind)) NULL else reasons[[kind]]
}

# The parts of a full path, to compare paths: the root (`/`, `~` or a drive
# such as `c:`) and then each part. `\` reads as `/`, and empty and `.` parts
# are dropped, so a trailing or doubled slash changes nothing. A path on a
# drive is lowercased, since Windows matches paths in any case.
host_path_parts <- function(path) {
  path <- gsub("\\", "/", path, fixed = TRUE)
  drive <- grepl("^[A-Za-z]:(/|$)", path)
  if (drive) {
    root <- substr(path, 1L, 2L)
    path <- substring(path, 3L)
  } else if (grepl("^~(/|$)", path)) {
    root <- "~"
    path <- substring(path, 2L)
  } else {
    root <- "/"
  }
  parts <- strsplit(path, "/", fixed = TRUE)[[1]]
  parts <- c(root, parts[nzchar(parts) & parts != "."])
  if (drive) tolower(parts) else parts
}

path_is_one_of <- function(parts, folders) {
  any(vapply(folders, function(folder) {
    identical(parts, host_path_parts(folder))
  }, logical(1)))
}

# The path is the folder or lies inside it.
path_is_within <- function(parts, folder) {
  folder <- host_path_parts(folder)
  length(parts) >= length(folder) &&
    identical(parts[seq_along(folder)], folder)
}

is_system_folder <- function(parts) {
  for (folder in names(CONTAINER_SYSTEM_FOLDERS)) {
    allowed <- CONTAINER_SYSTEM_FOLDERS[[folder]]
    if (path_is_within(parts, folder) &&
        !any(vapply(allowed, path_is_within, logical(1), parts = parts))) {
      return(TRUE)
    }
  }
  FALSE
}
