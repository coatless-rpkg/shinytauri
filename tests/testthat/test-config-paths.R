# Paths in _shinytauri.yml resolve against the directory that holds it,
# never against the working directory.

write_png <- function(path, marker = "") {
  fs::dir_create(fs::path_dir(path))
  sig <- as.raw(c(0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a))
  writeBin(c(sig, charToRaw(marker)), path)
  invisible(path)
}

local_config_app <- function(config = NULL, env = parent.frame()) {
  appdir <- withr::local_tempdir(.local_envir = env)
  writeLines("library(shiny)\nshinyApp(fluidPage(), function(input, output) {})",
             fs::path(appdir, "app.R"))
  if (!is.null(config)) {
    yaml::write_yaml(config, fs::path(appdir, "_shinytauri.yml"))
  }
  appdir
}

# Run the real export pipeline without shinylive, on a `platform`/`arch`
# host whose cargo-tauri is local_fake_tauri_build()'s.
local_fake_build <- function(platform = "linux", arch = "x64", env = parent.frame()) {
  local_mocked_bindings(
    convert_app_to_shinylive = function(appdir, destdir, ...) {
      out <- fs::path(destdir, "shinylive-app")
      fs::dir_create(out)
      writeLines("<html></html>", fs::path(out, "index.html"))
      out
    },
    resolve_app_dependencies = function(...) NULL,
    .env = env
  )
  local_fake_tauri_build(platform, arch, env = env)
}

# --- resolve_config_path() / resolve_config_paths() ---

test_that("resolve_config_path() resolves relative paths against the base", {
  base <- withr::local_tempdir()
  expect_equal(resolve_config_path("branding/icon.png", base),
               as.character(fs::path(base, "branding", "icon.png")))
  expect_equal(resolve_config_path("../shared/icon.png", fs::path(base, "app")),
               as.character(fs::path(base, "shared", "icon.png")))
})

test_that("resolve_config_path() takes a relative base from the working directory", {
  withr::local_dir(withr::local_tempdir())
  expect_equal(resolve_config_path("icon.png", "my-app"),
               as.character(fs::path(getwd(), "my-app", "icon.png")))
})

test_that("resolve_config_path() keeps absolute paths and expands ~", {
  base <- withr::local_tempdir()
  elsewhere <- withr::local_tempdir()
  abs_icon <- as.character(fs::path(elsewhere, "icon.png"))
  expect_equal(resolve_config_path(abs_icon, base), abs_icon)
  expect_equal(resolve_config_path("~/icons/icon.png", base),
               as.character(fs::path_abs(path.expand("~/icons/icon.png"))))
})

test_that("resolve_config_paths() resolves every build-machine path", {
  base <- withr::local_tempdir()
  elsewhere <- withr::local_tempdir()
  abs_splash <- as.character(fs::path(elsewhere, "logo.png"))
  config <- list(
    icon = "icon.png",
    icons = list(mac = "icons/icon.icns", win = "icons/icon.ico",
                 linux = "icons/icon.png"),
    splash = list(image = abs_splash, text = "Loading..."),
    tray = list(enabled = TRUE, icon = "tray.png"),
    signing = list(win = list(certificate_file = "certs/signing.pfx")),
    apps = list(
      list(id = "a", name = "A", path = "apps/a", icon = "icons/a.png"),
      list(id = "b", name = "B", path = "apps/b")
    )
  )
  resolved <- resolve_config_paths(config, base)
  at <- function(...) as.character(fs::path(base, ...))

  expect_equal(resolved$icon, at("icon.png"))
  expect_equal(resolved$icons$mac, at("icons", "icon.icns"))
  expect_equal(resolved$icons$win, at("icons", "icon.ico"))
  expect_equal(resolved$icons$linux, at("icons", "icon.png"))
  expect_equal(resolved$splash$image, abs_splash)
  expect_equal(resolved$splash$text, "Loading...")
  expect_equal(resolved$tray$icon, at("tray.png"))
  expect_equal(resolved$signing$win$certificate_file, at("certs", "signing.pfx"))
  expect_equal(resolved$apps[[1]]$path, at("apps", "a"))
  expect_equal(resolved$apps[[1]]$icon, at("icons", "a.png"))
  expect_equal(resolved$apps[[2]]$path, at("apps", "b"))
  expect_null(resolved$apps[[2]]$icon)

  # Resolving again changes nothing.
  expect_identical(resolve_config_paths(resolved, withr::local_tempdir()), resolved)
})

test_that("resolve_config_paths() leaves end-user paths and other values alone", {
  local_no_tauri_lookup()
  base <- withr::local_tempdir()
  config <- list(
    app = list(name = "App", log_dir = "logs"),
    dependencies = list(r = list(lib_path = "library")),
    container = list(volumes = list(data = "/app/data")),
    splash = list(image = NULL),
    tray = list(icon = 42)
  )
  expect_identical(resolve_config_paths(config, base), config)

  # An empty path counts as unset.
  resolved <- resolve_config_paths(list(icon = "", splash = list(image = "")), base)
  expect_null(resolved$icon)
  expect_null(resolved$splash$image)
})

# --- export(): single app ---

test_that("export() resolves config paths against the app directory", {
  local_no_tauri_lookup()
  elsewhere <- withr::local_tempdir()
  write_png(fs::path(elsewhere, "logo.png"), "absolute splash")

  appdir <- local_config_app(list(
    icons = list(win = "branding/icon.ico"),
    splash = list(image = as.character(fs::path(elsewhere, "logo.png"))),
    tray = list(enabled = TRUE, icon = "branding/tray.png")
  ))
  write_png(fs::path(appdir, "branding", "icon.ico"), "icon")
  write_png(fs::path(appdir, "branding", "tray.png"), "tray")

  # The working directory has files with the same relative names; they must
  # not be picked up.
  wd <- withr::local_tempdir()
  write_png(fs::path(wd, "branding", "icon.ico"), "wrong icon")
  write_png(fs::path(wd, "branding", "tray.png"), "wrong tray")
  withr::local_dir(wd)

  # A Windows target builds only on Windows; this pretends to be one.
  local_fake_build(platform = "win", arch = "x64")
  destdir <- fs::path(withr::local_tempdir(), "out")
  result <- export(appdir, destdir, platform = "win", verbose = FALSE)

  tauri_app <- result$tauri_app
  assets <- fs::path(tauri_app, "resources", "assets")
  expect_identical(readBin(fs::path(assets, "icon.ico"), "raw", 100),
                   readBin(fs::path(appdir, "branding", "icon.ico"), "raw", 100))
  expect_identical(readBin(fs::path(assets, "tray.png"), "raw", 100),
                   readBin(fs::path(appdir, "branding", "tray.png"), "raw", 100))
  # The shell page loads the splash image relative to itself, from ui/.
  expect_identical(readBin(fs::path(tauri_app, "ui", "assets", "splash-image.png"), "raw", 100),
                   readBin(fs::path(elsewhere, "logo.png"), "raw", 100))
})

test_that("the icon argument stays relative to the working directory", {
  local_no_tauri_lookup()
  appdir <- local_config_app()
  write_png(fs::path(appdir, "icon.png"), "app directory")
  wd <- withr::local_tempdir()
  write_png(fs::path(wd, "icon.png"), "working directory")
  withr::local_dir(wd)

  rec <- local_fake_build()
  destdir <- fs::path(withr::local_tempdir(), "out")
  result <- export(appdir, destdir, icon = "icon.png", platform = "linux",
                   verbose = FALSE)

  expect_identical(
    readBin(fs::path(result$tauri_app, "resources", "assets", "icon.png"), "raw", 100),
    readBin(fs::path(wd, "icon.png"), "raw", 100)
  )
  # cargo-tauri makes the app's icons from the same file.
  icon_run <- Filter(function(c) c$args[[1]] == "icon", rec$calls)[[1]]
  expect_same_path(icon_run$args[[2]], fs::path(wd, "icon.png"))
})

test_that("export() picks the icons entry for the target platform", {
  local_no_tauri_lookup()
  appdir <- local_config_app(list(
    icons = list(mac = "icons/icon.icns", linux = "icons/icon.png")
  ))
  write_png(fs::path(appdir, "icons", "icon.png"), "linux")
  withr::local_dir(withr::local_tempdir())

  # A Linux target builds only on Linux; this pretends to be one.
  local_fake_build(platform = "linux")
  destdir <- fs::path(withr::local_tempdir(), "out")
  result <- export(appdir, destdir, platform = "linux", verbose = FALSE)
  expect_identical(
    readBin(fs::path(result$tauri_app, "resources", "assets", "icon.png"), "raw", 100),
    readBin(fs::path(appdir, "icons", "icon.png"), "raw", 100)
  )
})

test_that("export() leaves out a missing icons override for the target system with a warning", {
  local_no_tauri_lookup()
  # The top-level icon wins over icons.mac, so check_config_icon() never
  # looks at icons.mac; only the build's icon overrides do.
  appdir <- local_config_app(list(
    icon = "icon.png",
    icons = list(mac = "icons/missing.icns")
  ))
  write_png(fs::path(appdir, "icon.png"), "app")
  withr::local_dir(withr::local_tempdir())

  rec <- local_fake_build(platform = "mac", arch = "arm64")
  destdir <- fs::path(withr::local_tempdir(), "out")
  cnd <- expect_warning(
    result <- export(appdir, destdir, platform = "mac", verbose = FALSE),
    class = "shinytauri_config_file_not_found"
  )
  expect_match(conditionMessage(cnd), "icons.mac", fixed = TRUE)
  expect_match(conditionMessage(cnd), "missing.icns", fixed = TRUE)
  # The app is built, with the .icns cargo-tauri made from the app icon.
  expect_length(Filter(function(c) c$args[[1]] == "icon", rec$calls), 1)
  expect_identical(
    readLines(fs::path(result$tauri_app, "src-tauri", "icons", "icon.icns")),
    "fake"
  )
  expect_length(fs::dir_ls(fs::path(result$tauri_app, "dist"), glob = "*.app"), 1)
})

test_that("check_unused_icons() names the icons entries one export leaves out", {
  config <- list(icons = list(win = "a.ico", mac = "b.icns", linux = "c.png"))
  expect_no_warning(check_unused_icons(config, "mac"))
  # The same file for every target, or a top-level icon, which wins
  expect_no_warning(check_unused_icons(
    list(icons = list(win = "a.png", mac = "a.png")), c("win", "mac")
  ))
  expect_no_warning(check_unused_icons(c(config, icon = "d.png"),
                                       c("win", "mac", "linux")))

  w <- expect_warning(
    unused <- check_unused_icons(config, c("win", "mac", "linux")),
    class = "shinytauri_icons_unused"
  )
  expect_equal(unused, c("icons.mac", "icons.linux"))
  msg <- gsub("[[:space:]]+", " ", cli::ansi_strip(conditionMessage(w)))
  expect_match(msg, "icons.win, the entry for the first target platform",
               fixed = TRUE)
  expect_match(msg, "icons.mac and icons.linux are not used.", fixed = TRUE)
  expect_match(msg, "platform = \"mac\"", fixed = TRUE)

  # Without an entry for the first target platform, the build has no icon.
  w <- expect_warning(
    unused <- check_unused_icons(list(icons = list(mac = "b.icns")),
                                 c("win", "mac")),
    class = "shinytauri_icons_unused"
  )
  expect_equal(unused, "icons.mac")
  expect_match(gsub("[[:space:]]+", " ", cli::ansi_strip(conditionMessage(w))),
               "\"win\". That entry is not set, so the build has no app icon.",
               fixed = TRUE)
})

test_that("export() warns about the icons entries it leaves out", {
  local_no_tauri_lookup()
  appdir <- local_config_app(list(
    icons = list(linux = "icons/icon.png", win = "icons/icon.ico")
  ))
  write_png(fs::path(appdir, "icons", "icon.png"), "linux")
  write_png(fs::path(appdir, "icons", "icon.ico"), "win")
  withr::local_dir(withr::local_tempdir())
  local_fake_build()

  # Tauri builds only for the system it runs on, so two target systems
  # cannot build.
  expect_warning(
    expect_no_error(
      export(appdir, fs::path(withr::local_tempdir(), "out"),
             platform = c("linux", "win"), build = FALSE, verbose = FALSE)
    ),
    class = "shinytauri_icons_unused"
  )

  # The icon argument overrides icons, so nothing is left out by mistake.
  expect_no_warning(expect_no_error(
    export(appdir, fs::path(withr::local_tempdir(), "out"),
           icon = fs::path(appdir, "icons", "icon.png"),
           platform = c("linux", "win"), build = FALSE, verbose = FALSE)
  ))
})

test_that("export() stops when the configured icon does not exist", {
  local_no_tauri_lookup()
  appdir <- local_config_app(list(icons = list(linux = "icons/missing.png")))
  wd <- withr::local_tempdir()
  write_png(fs::path(wd, "icons", "missing.png"))
  withr::local_dir(wd)

  local_fake_build()
  destdir <- fs::path(withr::local_tempdir(), "out")
  err <- expect_error(
    export(appdir, destdir, platform = "linux", verbose = FALSE),
    class = "shinytauri_config_file_not_found"
  )
  msg <- cli::ansi_strip(conditionMessage(err))
  expect_match(msg, "icons.linux", fixed = TRUE)
  expect_match(msg, basename(appdir), fixed = TRUE)
  expect_false(fs::dir_exists(destdir))
})

test_that("export() warns about a missing splash image or tray icon and builds without it", {
  local_no_tauri_lookup()
  appdir <- local_config_app(list(
    splash = list(image = "assets/logo.png"),
    tray = list(enabled = TRUE, icon = "assets/tray.png")
  ))
  # Present in the working directory only: the old behaviour picked these up.
  wd <- withr::local_tempdir()
  write_png(fs::path(wd, "assets", "logo.png"))
  write_png(fs::path(wd, "assets", "tray.png"))
  withr::local_dir(wd)

  local_fake_build()
  destdir <- fs::path(withr::local_tempdir(), "out")
  # Record only the missing-file warnings; any other warning still propagates.
  rec <- mockery::mock()
  result <- withCallingHandlers(
    export(appdir, destdir, platform = "linux", verbose = FALSE),
    shinytauri_config_file_not_found = function(w) {
      rec(cli::ansi_strip(conditionMessage(w)))
      invokeRestart("muffleWarning")
    }
  )
  warnings <- lapply(mockery::mock_args(rec), `[[`, 1L)

  expect_length(warnings, 2)
  expect_match(warnings[[1]], "splash.image", fixed = TRUE)
  expect_match(warnings[[1]], fs::path("assets", "logo.png"), fixed = TRUE)
  expect_match(warnings[[1]], basename(appdir), fixed = TRUE)
  expect_match(warnings[[2]], "tray.icon", fixed = TRUE)

  tauri_app <- result$tauri_app
  expect_length(list.files(fs::path(tauri_app, "resources", "assets")), 0)
  expect_false(fs::file_exists(fs::path(tauri_app, "ui", "assets", "splash-image.png")))
  lifecycle <- readLines(fs::path(tauri_app, "ui", "lifecycle.html"))
  expect_false(any(grepl("assets/splash-image.png", lifecycle, fixed = TRUE)))
})

test_that("export() warns about an icon smaller than 1024 pixels and still uses it", {
  local_no_tauri_lookup()
  appdir <- local_config_app(list(icon = "branding/icon.png"))
  fs::dir_create(fs::path(appdir, "branding"))
  fs::file_copy(local_png_icon(300), fs::path(appdir, "branding", "icon.png"))
  withr::local_dir(withr::local_tempdir())
  rec <- local_fake_build()

  w <- expect_warning(
    export(appdir, fs::path(withr::local_tempdir(), "out"),
           platform = "linux", verbose = FALSE),
    class = "shinytauri_icon_too_small"
  )
  expect_match(cli::ansi_strip(conditionMessage(w)), "300x300", fixed = TRUE)
  # The build still gives it to cargo-tauri, which makes every icon size from it.
  icon_runs <- Filter(function(c) c$args[[1]] == "icon", rec$calls)
  expect_length(icon_runs, 1)
  expect_same_path(icon_runs[[1]]$args[[2]], fs::path(appdir, "branding", "icon.png"))
})

test_that("export() warns about a missing certificate only when signing Windows builds", {
  local_no_tauri_lookup()
  appdir <- local_config_app(list(
    signing = list(win = list(certificate_file = "certs/missing.pfx"))
  ))
  withr::local_dir(withr::local_tempdir())
  withr::local_envvar(WIN_CSC_LINK = NA, WIN_CSC_KEY_PASSWORD = NA,
                      CSC_LINK = NA, CSC_KEY_PASSWORD = "secret")
  local_fake_build(platform = "win", arch = "x64")

  expect_no_warning(expect_no_error(
    export(appdir, fs::path(withr::local_tempdir(), "out"), platform = "win",
           verbose = FALSE)
  ))

  # The sign argument turns signing on without signing.sign in the config.
  expect_warning(
    expect_warning(
      expect_no_error(
        export(appdir, fs::path(withr::local_tempdir(), "out"), platform = "win",
               sign = TRUE, verbose = FALSE)
      ),
      class = "shinytauri_sign_not_implemented"
    ),
    "signing.win.certificate_file",
    class = "shinytauri_config_file_not_found"
  )
})

# --- export(): multi-app suite ---

test_that("export() resolves suite paths against the suite root", {
  local_no_tauri_lookup()
  suite <- withr::local_tempdir()
  for (id in c("dash", "admin")) {
    fs::dir_create(fs::path(suite, "apps", id))
    writeLines("library(shiny)\nshinyApp(fluidPage(), function(input, output) {})",
               fs::path(suite, "apps", id, "app.R"))
  }
  # A third app lives outside the suite root and is referenced by absolute path.
  outside <- withr::local_tempdir()
  writeLines("library(shiny)\nshinyApp(fluidPage(), function(input, output) {})",
             fs::path(outside, "app.R"))
  write_png(fs::path(suite, "branding", "icon.png"), "suite icon")
  write_png(fs::path(suite, "branding", "logo.png"), "suite splash")
  write_png(fs::path(suite, "branding", "dash.png"), "dash icon")
  yaml::write_yaml(list(
    app = list(name = "Suite"),
    build = list(type = "r-shiny", runtime_strategy = "system"),
    icon = "branding/icon.png",
    splash = list(image = "branding/logo.png"),
    apps = list(
      list(id = "dash", name = "Dash", path = "apps/dash",
           icon = "branding/dash.png"),
      list(id = "admin", name = "Admin", path = "./apps/admin",
           icon = "branding/missing.png"),
      list(id = "extra", name = "Extra", path = as.character(outside))
    )
  ), fs::path(suite, "_shinytauri.yml"))
  withr::local_dir(withr::local_tempdir())

  local_fake_build()
  local_suite_build_ok()
  local_mocked_bindings(
    build_for_platforms = function(...) invisible(NULL),
    validate_build_output = function(...) invisible(NULL)
  )
  destdir <- fs::path(withr::local_tempdir(), "out")
  expect_warning(
    result <- export(suite, destdir, platform = "linux", verbose = FALSE),
    "admin",
    class = "shinytauri_config_file_not_found"
  )

  tauri_app <- result$tauri_app
  assets <- fs::path(tauri_app, "resources", "assets")
  expect_identical(readBin(fs::path(assets, "icon.png"), "raw", 100),
                   readBin(fs::path(suite, "branding", "icon.png"), "raw", 100))
  # The shell page loads the splash image relative to itself, from ui/.
  expect_identical(readBin(fs::path(tauri_app, "ui", "assets", "splash-image.png"), "raw", 100),
                   readBin(fs::path(suite, "branding", "logo.png"), "raw", 100))
  # So does the launcher, its app icons.
  expect_identical(readBin(fs::path(tauri_app, "ui", "assets", "apps", "dash.png"), "raw", 100),
                   readBin(fs::path(suite, "branding", "dash.png"), "raw", 100))
  expect_true(fs::file_exists(fs::path(tauri_app, "resources", "apps", "extra", "app.R")))

  manifest <- jsonlite::fromJSON(fs::path(tauri_app, "resources", "apps-manifest.json"),
                                 simplifyVector = FALSE)
  icons <- lapply(manifest$apps, function(a) a$icon)
  expect_equal(icons[[1]], "assets/apps/dash.png")
  expect_null(icons[[2]])
  expect_null(icons[[3]])
})

# --- build_tauri_app() ---

test_that("a config passed to build_tauri_app() uses the working directory", {
  local_no_tauri_lookup()
  app_dir <- withr::local_tempdir()
  writeLines("<html></html>", fs::path(app_dir, "index.html"))
  wd <- withr::local_tempdir()
  write_png(fs::path(wd, "logo.png"), "working directory")
  withr::local_dir(wd)

  local_fake_build()
  output_dir <- fs::path(withr::local_tempdir(), "tauri-app")
  expect_warning(
    build_tauri_app(
      app_dir, output_dir, app_name = "Direct", platform = "linux",
      config = list(splash = list(image = "logo.png"),
                    tray = list(enabled = TRUE, icon = "missing.png")),
      verbose = FALSE
    ),
    "tray.icon",
    class = "shinytauri_config_file_not_found"
  )
  expect_identical(
    readBin(fs::path(output_dir, "ui", "assets", "splash-image.png"), "raw", 100),
    readBin(fs::path(wd, "logo.png"), "raw", 100)
  )
  expect_false(fs::file_exists(fs::path(output_dir, "resources", "assets", "missing.png")))
})

# --- app_check() ---

test_that("app_check() looks up configured files in the app directory", {
  local_no_tauri_lookup()
  local_tauri_toolchain_ok()
  appdir <- local_config_app(list(
    icon = "branding/icon.png",
    splash = list(image = "branding/logo.png"),
    tray = list(icon = "branding/missing.png")
  ))
  write_png(fs::path(appdir, "branding", "icon.png"))
  write_png(fs::path(appdir, "branding", "logo.png"))
  wd <- withr::local_tempdir()
  write_png(fs::path(wd, "branding", "missing.png"))
  withr::local_dir(wd)

  result <- app_check(appdir, verbose = FALSE)
  expect_false(any(grepl("icon file not found", result$errors, fixed = TRUE)))
  expect_false(any(grepl("splash.image", result$warnings, fixed = TRUE)))
  expect_true(any(grepl("tray.icon file not found", result$warnings, fixed = TRUE)))
  expect_true(any(grepl(basename(appdir), result$warnings, fixed = TRUE)))
})

test_that("app_check() fails when the configured icon does not exist", {
  local_no_tauri_lookup()
  local_tauri_toolchain_ok()
  appdir <- local_config_app(list(icons = list(linux = "icons/missing.png")))
  wd <- withr::local_tempdir()
  write_png(fs::path(wd, "icons", "missing.png"))
  withr::local_dir(wd)

  result <- app_check(appdir, platform = "linux", verbose = FALSE)
  expect_false(result$pass)
  expect_true(any(grepl("icons.linux file not found", result$errors, fixed = TRUE)))
})

test_that("app_check() warns about an icon smaller than 1024 pixels", {
  local_no_tauri_lookup()
  local_tauri_toolchain_ok()
  appdir <- local_config_app(list(icon = "branding/icon.png"))
  fs::dir_create(fs::path(appdir, "branding"))
  fs::file_copy(local_png_icon(128), fs::path(appdir, "branding", "icon.png"))
  withr::local_dir(withr::local_tempdir())

  # Tauri makes the icons for every platform from the one PNG, so the size
  # matters for each, and the warning comes once. The default shinylive
  # strategy fails the check where shinylive is not installed, so look for
  # the icon in the errors rather than at `pass`.
  for (platform in list(c("win", "linux"), "linux")) {
    result <- app_check(appdir, platform = platform, verbose = FALSE)
    expect_false(any(grepl("128x128", result$errors, fixed = TRUE)))
    too_small <- grepl("128x128", result$warnings, fixed = TRUE)
    expect_equal(sum(too_small), 1)
    msg <- gsub("[[:space:]]+", " ", cli::ansi_strip(result$warnings[too_small]))
    expect_match(msg, basename(appdir), fixed = TRUE)
  }
})

test_that("app_check() warns about the icons entries export() leaves out", {
  local_no_tauri_lookup()
  local_tauri_toolchain_ok()
  appdir <- local_config_app(list(
    icons = list(linux = "icons/icon.png", win = "icons/icon.ico")
  ))
  write_png(fs::path(appdir, "icons", "icon.png"))
  write_png(fs::path(appdir, "icons", "icon.ico"))
  withr::local_dir(withr::local_tempdir())

  result <- app_check(appdir, platform = c("linux", "win"), verbose = FALSE)
  expect_false(any(grepl("not used", result$errors, fixed = TRUE)))
  expect_true(any(grepl("icons.win is not used", result$warnings, fixed = TRUE)))
  expect_false(any(grepl("not used",
                         app_check(appdir, platform = "win", verbose = FALSE)$warnings,
                         fixed = TRUE)))
})

test_that("app_check() reports a missing certificate when signing Windows builds", {
  local_no_tauri_lookup()
  local_tauri_toolchain_ok()
  appdir <- local_config_app(list(
    signing = list(win = list(certificate_file = "certs/missing.pfx"))
  ))
  withr::local_envvar(WIN_CSC_LINK = NA, WIN_CSC_KEY_PASSWORD = NA,
                      CSC_LINK = NA, CSC_KEY_PASSWORD = "secret")

  unsigned <- app_check(appdir, platform = "win", verbose = FALSE)
  expect_false(any(grepl("certificate_file", unsigned$warnings, fixed = TRUE)))

  signed <- app_check(appdir, platform = "win", sign = TRUE, verbose = FALSE)
  expect_true(any(grepl("signing.win.certificate_file file not found",
                        signed$warnings, fixed = TRUE)))
})

test_that("a single shinylive app's _brand.yml styles its startup screen", {
  appdir <- local_config_app()
  yaml::write_yaml(
    list(color = list(background = "#222222", foreground = "#ffffff")),
    fs::path(appdir, "_brand.yml")
  )
  local_fake_build()
  destdir <- fs::path(withr::local_tempdir(), "out")
  result <- export(appdir, destdir, app_type = "r-shiny", runtime_strategy = "shinylive",
                   verbose = FALSE)
  lifecycle <- paste(readLines(fs::path(result$tauri_app, "ui", "lifecycle.html")), collapse = "\n")
  expect_match(lifecycle, "--se-background: #222222;", fixed = TRUE)
})

test_that("a single system app's _brand.yml styles its startup screen", {
  appdir <- local_config_app()
  yaml::write_yaml(
    list(color = list(background = "#222222", foreground = "#ffffff")),
    fs::path(appdir, "_brand.yml")
  )
  local_fake_build()
  destdir <- fs::path(withr::local_tempdir(), "out")
  result <- export(appdir, destdir, app_type = "r-shiny", runtime_strategy = "system",
                   verbose = FALSE)
  lifecycle <- paste(readLines(fs::path(result$tauri_app, "ui", "lifecycle.html")), collapse = "\n")
  expect_match(lifecycle, "--se-background: #222222;", fixed = TRUE)
})

test_that("a _brand.yml saved on Windows styles the startup screen", {
  appdir <- local_config_app()
  # A UTF-8 byte-order mark, CRLF line endings and an upper-case hex colour
  path <- fs::path(appdir, "_brand.yml")
  writeBin(c(as.raw(c(0xef, 0xbb, 0xbf)),
             charToRaw("color:\r\n  background: \"#1A1A2E\"\r\n")), path)
  local_fake_build()
  destdir <- fs::path(withr::local_tempdir(), "out")
  result <- export(appdir, destdir, app_type = "r-shiny", runtime_strategy = "system",
                   verbose = FALSE)
  lifecycle <- paste(readLines(fs::path(result$tauri_app, "ui", "lifecycle.html")), collapse = "\n")
  expect_match(lifecycle, "--se-background: #1a1a2e;", fixed = TRUE)
})
