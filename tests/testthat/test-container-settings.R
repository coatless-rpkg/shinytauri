# --- The Dockerfile writers ---

test_that("the writers keep their old paths by default", {
  local_no_r_lookup()
  local_mocked_bindings(query_sysreqs = function(...) character(0))
  out <- withr::local_tempdir()
  app_dir <- fs::path(out, "src", "app")
  fs::dir_create(app_dir)
  jsonlite::write_json(
    list(language = "r", packages = list("shiny", "ggplot2")),
    fs::path(app_dir, "dependencies.json"),
    auto_unbox = TRUE
  )

  copy_and_bake_dockerfiles(out, "r-shiny", verbose = FALSE)

  dockerfile <- fs::path(out, "dockerfiles", "Dockerfile")
  expect_true(fs::file_exists(dockerfile))
  expect_true(any(grepl("ggplot2", readLines(dockerfile))))
})

# copy_and_bake_dockerfiles() copies every file of the folder, and the image
# label covers only these two: a third file must be noticed.
test_that("each Dockerfile folder holds only the Dockerfile and its entrypoint", {
  for (d in c("r-shiny", "py-shiny", "r-py-shiny")) {
    dir <- system.file("dockerfiles", d, package = "shinytauri")
    expect_equal(sort(list.files(dir, all.files = TRUE, no.. = TRUE)),
                 c("Dockerfile", "entrypoint.sh"), info = d)
  }
})

test_that("manifests given are used as given, and none reads the dependency file", {
  local_mocked_bindings(query_sysreqs = function(...) character(0))
  out <- withr::local_tempdir()
  template <- system.file("dockerfiles", "r-shiny", package = "shinytauri")
  dep <- file.path(out, "dependencies.json")
  jsonlite::write_json(list(language = "r", packages = list("ggplot2")), dep,
                       auto_unbox = TRUE)

  dest <- withr::local_tempdir()
  fs::file_copy(list.files(template, full.names = TRUE), dest)
  bake_dockerfile_dependencies(
    out, dest, dependency_file = dep,
    manifests = list(one = list(language = "r", packages = list("rematch"),
                                repos = list("https://cloud.r-project.org")))
  )
  lines <- readLines(file.path(dest, "Dockerfile"))
  expect_true(any(grepl("'rematch'", lines, fixed = TRUE)))
  expect_false(any(grepl("ggplot2", lines, fixed = TRUE)))

  dest2 <- withr::local_tempdir()
  fs::file_copy(list.files(template, full.names = TRUE), dest2)
  bake_dockerfile_dependencies(out, dest2, dependency_file = file.path(out, "none.json"))
  expect_identical(readLines(file.path(dest2, "Dockerfile")),
                   readLines(file.path(template, "Dockerfile")))
})

# --- The entrypoint's hash in the Dockerfile ---

test_that("the Dockerfile's last line names the entrypoint's hash", {
  local_no_r_lookup()
  d <- withr::local_tempdir()
  process_templates(d, "C", "r-shiny", runtime_strategy = "container",
                    config = list(app = list(version = "1.0.0")), verbose = FALSE)

  dockerfile_dir <- fs::path(d, "resources", "dockerfiles")
  lines <- readLines(fs::path(dockerfile_dir, "Dockerfile"))
  last <- lines[[length(lines)]]
  expect_equal(
    last,
    paste("# shinytauri: entrypoint.sh sha256",
          unname(tools::sha256sum(fs::path(dockerfile_dir, "entrypoint.sh"))))
  )
  expect_match(last, "^# shinytauri: entrypoint\\.sh sha256 [0-9a-f]{64}$")
  expect_equal(sum(startsWith(lines, "# shinytauri: entrypoint.sh")), 1)
})

test_that("the hash line follows a Dockerfile with no final newline", {
  d <- withr::local_tempdir()
  cat("FROM x", file = fs::path(d, "Dockerfile"))
  writeLines("echo a", fs::path(d, "entrypoint.sh"))

  line <- expect_invisible(write_entrypoint_hash(d))

  expect_equal(readLines(fs::path(d, "Dockerfile")), c("FROM x", line))
  expect_equal(
    line,
    paste("# shinytauri: entrypoint.sh sha256",
          unname(tools::sha256sum(fs::path(d, "entrypoint.sh"))))
  )
})

test_that("a changed entrypoint changes the Dockerfile", {
  a <- withr::local_tempdir()
  b <- withr::local_tempdir()
  writeLines("FROM x", fs::path(a, "Dockerfile"))
  writeLines("FROM x", fs::path(b, "Dockerfile"))
  writeLines("echo a", fs::path(a, "entrypoint.sh"))
  writeLines("echo b", fs::path(b, "entrypoint.sh"))

  write_entrypoint_hash(a)
  write_entrypoint_hash(b)

  last_line <- function(dir) utils::tail(readLines(fs::path(dir, "Dockerfile")), 1)
  expect_false(identical(last_line(a), last_line(b)))
})

# --- A numeric container tag ---

test_that("a numeric container tag becomes text with a warning", {
  read_tag <- function(tag) {
    config <- merge_config_deep(default_config(), list(container = list(tag = tag)))
    validate_config(config)$container$tag
  }

  expect_warning(
    tag <- read_tag(4.1),
    "was read as the number 4.1",
    fixed = TRUE,
    class = "shinytauri_container_tag_number"
  )
  expect_equal(tag, "4.1")

  expect_warning(tag <- read_tag(1e5), class = "shinytauri_container_tag_number")
  expect_equal(tag, "100000")

  expect_warning(tag <- read_tag(4L), class = "shinytauri_container_tag_number")
  expect_equal(tag, "4")
})

test_that("a text tag passes through", {
  config <- merge_config_deep(default_config(), list(container = list(tag = "4.10")))

  expect_no_warning(config <- validate_config(config))
  expect_equal(config$container$tag, "4.10")
})

# --- The container settings checks ---

test_that("valid settings pass", {
  images <- c(
    "rocker/shiny:4.6.2",
    paste0("ghcr.io/o/app@sha256:", strrep("a", 64)),
    "localhost:5000/a/b_c__d-e"
  )
  for (image in images) {
    container <- list(
      image = image,
      tag = "v1.0_rc-2",
      env = list(MODE = "x", N = 3, ON = TRUE),
      volumes = list(
        mydata = "/data",
        "~/proj/data" = "/data:ro",
        "/run/media/u/disk" = "/mnt",
        "/var/folders/x/y" = "/tmp/y",
        "/var/home/u/data" = "/data2",
        "/var/mnt/disk" = "/mnt2",
        "/var/opt/x" = "/opt",
        "C:\\Users\\Zo\\data" = "/app/data"
      )
    )

    expect_true(check_container_settings(list(container = container), "my-app"))
    expect_equal(
      container_settings_problems(
        container$image, container$tag, container$volumes, container$env,
        "my-app"
      ),
      list()
    )
  }
})

test_that("empty volumes and env pass, as the defaults have them", {
  # YAML reads `[]` as list() and `{}` as a named empty list.
  for (empty in list(list(), stats::setNames(list(), character(0)))) {
    container <- list(volumes = empty, env = empty)
    expect_true(check_container_settings(list(container = container), "my-app"))
  }
  expect_true(check_container_settings(default_config(), "my-app"))
})

test_that("bad images stop with a class", {
  bad <- c(
    "r.io/Rocker/shiny",
    "-x",
    "a b",
    "a//b",
    "img:",
    "img@sha256:abc",
    paste0(strrep("a", 256), ":1"),
    # `image: >` in YAML gives a final newline.
    "rocker/shiny\n"
  )
  for (image in bad) {
    expect_error(
      check_container_settings(list(container = list(image = image)), "my-app"),
      class = "shinytauri_invalid_container_image",
      info = image
    )
  }

  longest <- list(container = list(image = paste0(strrep("a", 255), ":1")))
  expect_true(check_container_settings(longest, "my-app"))
})

test_that("a slug over 244 characters stops when no image is set", {
  expect_error(
    check_container_settings(list(), strrep("a", 245)),
    class = "shinytauri_invalid_container_image"
  )
  expect_true(check_container_settings(
    list(container = list(image = "rocker/shiny")),
    strrep("a", 245)
  ))
  expect_true(check_container_settings(list(), strrep("a", 244)))
})

test_that("bad tags stop with a class", {
  # `tag: |` in YAML gives "v1\n".
  for (tag in c("-x", ".x", "a b", strrep("a", 129), "a+b", "v1\n")) {
    expect_error(
      check_container_settings(list(container = list(tag = tag)), "my-app"),
      class = "shinytauri_invalid_container_tag",
      info = tag
    )
  }

  expect_true(check_container_settings(
    list(container = list(tag = strrep("a", 128))),
    "my-app"
  ))
})

test_that("a YAML block scalar's final newline stops the image and the tag", {
  # `|` and `>` keep the last line break, so the value ends in "\n".
  container <- yaml::yaml.load("tag: |\n  v1\n")
  expect_equal(container$tag, "v1\n")
  expect_error(
    check_container_settings(list(container = container), "my-app"),
    class = "shinytauri_invalid_container_tag"
  )

  container <- yaml::yaml.load("image: >\n  rocker/shiny\n")
  expect_equal(container$image, "rocker/shiny\n")
  expect_error(
    check_container_settings(list(container = container), "my-app"),
    class = "shinytauri_invalid_container_image"
  )
})

test_that("bad env stops with a class", {
  bad <- list(
    list("a"),
    list("1A" = "x"),
    list("A-B" = "x"),
    list(PORT = "1"),
    list(HOST = "x"),
    list(A = list(1)),
    list(A = c("x", "y")),
    list(A = NA),
    stats::setNames(list("x"), "A\n")
  )
  for (env in bad) {
    expect_error(
      check_container_settings(list(container = list(env = env)), "my-app"),
      class = "shinytauri_invalid_container_env",
      info = deparse(env)
    )
  }

  expect_error(
    check_container_settings(list(container = list(env = list(PORT = "1"))), "my-app"),
    "shinytauri sets it",
    fixed = TRUE,
    class = "shinytauri_invalid_container_env"
  )
})

test_that("unsafe volumes stop with a class", {
  hosts <- c(
    ".", "..", "./data", "data/x", "~user", "a/../b", "/a,b", "/a:b",
    "/", "~", "~/", "C:", "C:\\", "c:/",
    "/home", "/var/home", "/Users/", "c:\\users",
    "~/.docker", "~/.docker/run/", "~/.colima", "/private",
    "~/.shinytauri", "~/.shinytauri/runtimes",
    "/etc", "/etc/ssl", "/var/run", "/var/roothome", "/var/usrlocal/bin",
    "/run/user/1000", "/private/var/run",
    "C:\\WINDOWS\\System32", "c:/program files (x86)/x",
    "/tmp/docker.sock", "//./pipe/docker_engine"
  )
  bad <- c(
    lapply(hosts, function(host) stats::setNames(list("/data"), host)),
    lapply(
      c(
        "data", "/", "/app", "/app/", "/data:Z", "/data,ro", "/data:ro:rw",
        "/data:ro\n"
      ),
      function(container) list(mydata = container)
    ),
    list(list("/data"), list(x = 1))
  )
  for (volumes in bad) {
    expect_error(
      check_container_settings(list(container = list(volumes = volumes)), "my-app"),
      class = "shinytauri_unsafe_container_volume",
      info = deparse(volumes)
    )
  }
})

test_that("the volume reasons are the wrapper's", {
  reasons <- c(
    "/etc" = "it is a system folder.",
    "~" = "it is your home folder or a folder above it.",
    "~/.shinytauri" = "it holds shinytauri's runtimes and libraries.",
    "/tmp/docker.sock" = "it gives access to the container engine.",
    # The system rule comes before the socket rule, as in the wrapper.
    "/var/run/docker.sock" = "it is a system folder.",
    "/" = "it is the root of a disk.",
    "./data" = "it is not a full path.",
    "/a:b" = "it holds a `:` or `,`.",
    "a/../b" = "it climbs out of its folder with `..`."
  )
  for (host in names(reasons)) {
    volumes <- stats::setNames(list("/data"), host)
    cnd <- expect_error(
      check_container_settings(list(container = list(volumes = volumes)), "my-app"),
      class = "shinytauri_unsafe_container_volume"
    )
    header <- cnd$message[[1]]
    expect_true(endsWith(header, reasons[[host]]), info = paste(host, "gave:", header))
  }
})

test_that("every problem is listed", {
  problems <- container_settings_problems(
    image = "-x",
    tag = "-y",
    volumes = list("/etc" = "/data"),
    env = list(PORT = 1),
    app_slug = "my-app"
  )

  expect_equal(
    vapply(problems, function(p) p$class, character(1)),
    c(
      "shinytauri_invalid_container_image",
      "shinytauri_invalid_container_tag",
      "shinytauri_invalid_container_env",
      "shinytauri_unsafe_container_volume"
    )
  )
  # Each message reads its values from its own environment.
  headers <- vapply(
    problems,
    function(p) cli::format_inline(p$message[[1]], .envir = p$env),
    character(1)
  )
  expect_match(headers[[1]], "-x", fixed = TRUE)
  expect_match(headers[[2]], "-y", fixed = TRUE)
  expect_match(headers[[3]], "PORT", fixed = TRUE)
  expect_match(headers[[4]], "/etc", fixed = TRUE)
})

# --- The engine on the build machine ---

test_that("export warns with a class when the build machine has no engine", {
  local_no_tauri_lookup()
  local_no_r_lookup()
  skip_if_not_installed("renv")
  local_no_repo_check()
  local_no_sysreqs_lookup()
  local_mocked_bindings(validate_container_available = function(...) cli::cli_abort("none"))
  app <- local_stub_app()
  dest <- file.path(withr::local_tempdir(), "export")

  r <- NULL
  cnd <- expect_warning(
    r <- export(app, dest, runtime_strategy = "container", build = FALSE,
                overwrite = TRUE, verbose = FALSE),
    class = "shinytauri_container_engine_unavailable"
  )

  expect_match(conditionMessage(cnd), "Container engine not available on build machine",
               fixed = TRUE)
  expect_false(is.null(r$converted_app))
})

# --- The settings fixtures the wrapper reads ---

# The lines of the shinytauri.json that a container app with these container
# settings gets: the code that wrote inst/tauri/wrapper/tests/fixtures.
container_fixture_lines <- function(container) {
  cfg <- validate_config(merge_config_deep(default_config(), list(container = container)))
  vars <- generate_template_variables(
    app_name = "Demo App", app_slug = "demo-app", app_type = "r-shiny",
    runtime_strategy = "container", icon = NULL, backend_module = "container",
    brand = list(), config = cfg
  )
  readLines(write_shinytauri_json(withr::local_tempdir(), vars))
}

test_that("the container fixtures are what R writes", {
  fixtures <- list(
    "container-plain.json" = list(tag = "4.6.2"),
    "container-volumes-env.json" = list(
      tag = "4.6.2",
      volumes = list("~/data" = "/data", mydata = "/cache:ro"),
      env = list(MODE = "prod", LEVEL = 4.1, DEBUG = TRUE, ZED = "z")
    )
  )
  for (name in names(fixtures)) {
    # .Rbuildignore drops the wrapper's tests/ from the package.
    committed <- system.file("tauri", "wrapper", "tests", "fixtures", name,
                             package = "shinytauri")
    skip_if(committed == "", paste(name, "is not in the installed package"))
    expect_identical(container_fixture_lines(fixtures[[name]]), readLines(committed),
                     label = name)
  }
})
