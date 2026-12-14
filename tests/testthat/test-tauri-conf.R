# The generated tauri.conf.json and Cargo.toml, the icon set, and the seam
# that runs cargo-tauri.

demo_conf <- function(config = list(), bundles = c("app", "dmg")) {
  tauri_conf("Demo App", "demo-app", "1.0.0", "com.shinytauri.demo-app",
             config, bundles)
}

# A generated project holding the default icons.
local_icon_project <- function(env = parent.frame()) {
  out <- withr::local_tempdir(.local_envir = env)
  setup_tauri_project(out, verbose = FALSE)
  out
}

# Records each run_tauri_cli() call instead of running cargo-tauri.
local_cli_recorder <- function(env = parent.frame()) {
  rec <- new.env()
  rec$calls <- list()
  local_mocked_bindings(
    run_tauri_cli = function(cli, args, project_dir, env = "current", verbose = TRUE) {
      rec$calls <- c(rec$calls, list(list(cli = cli, args = args, project_dir = project_dir)))
      invisible(list(status = 0L, stdout = "", stderr = ""))
    },
    .env = env
  )
  rec
}

md5 <- function(path) unname(tools::md5sum(path))

test_that("default_bundles gives each system its installers", {
  expect_equal(default_bundles("mac"), c("app", "dmg"))
  expect_equal(default_bundles("win"), "nsis")
  expect_equal(default_bundles("linux"), "appimage")
})

test_that("the default tauri.conf.json matches the contract", {
  out <- withr::local_tempdir()
  write_tauri_conf(out, tauri_conf("Demo App", "demo-app", "1.0.0", "com.shinytauri.demo-app", list(), c("app", "dmg")))
  expect_snapshot(cat(readLines(file.path(out, "src-tauri", "tauri.conf.json")), sep = "\n"))
  conf <- jsonlite::read_json(file.path(out, "src-tauri", "tauri.conf.json"))
  expect_equal(conf$app$windows, list())
  expect_null(conf$app$withGlobalTauri)
})

test_that("show_dev_tools selects the devtools feature", {
  conf <- demo_conf(list(menu = list(show_dev_tools = TRUE)))
  expect_equal(conf$build$features, I("devtools"))
  out <- withr::local_tempdir()
  path <- write_tauri_conf(out, conf)
  expect_match(paste(readLines(path), collapse = "\n"), '"features": ["devtools"]', fixed = TRUE)

  expect_null(demo_conf(list())$build$features)
})

test_that("tauri.conf.json selects the tray feature with tray.enabled", {
  features <- function(config) {
    path <- write_tauri_conf(withr::local_tempdir(), demo_conf(config))
    jsonlite::read_json(path)$build$features
  }
  expect_null(features(list()))
  expect_null(features(list(tray = list(enabled = FALSE))))
  expect_equal(features(list(tray = list(enabled = TRUE))), list("tray"))
  expect_equal(features(list(menu = list(show_dev_tools = TRUE), tray = list(enabled = TRUE))),
               list("devtools", "tray"))
})

test_that("write_tauri_conf keeps one-item arrays as arrays and returns the path invisibly", {
  out <- withr::local_tempdir()
  result <- withVisible(write_tauri_conf(out, demo_conf(bundles = "nsis")))
  expect_false(result$visible)
  expect_equal(fs::path(result$value), fs::path(out, "src-tauri", "tauri.conf.json"))
  conf <- jsonlite::read_json(result$value)
  expect_equal(conf$bundle$targets, list("nsis"))
  expect_equal(conf$app$security$capabilities, list("shell-pages", "usage-page"))
  expect_equal(conf$app$security$dangerousDisableAssetCspModification, list("style-src"))
})

test_that("the crate's own tauri.conf.json lists the capabilities tauri_conf() writes", {
  # The wrapper's tests and checks build with the crate's file, an app with
  # the generated one.
  generated <- jsonlite::read_json(write_tauri_conf(withr::local_tempdir(), demo_conf()))
  own <- jsonlite::read_json(
    system.file("tauri", "wrapper", "tauri.conf.json", package = "shinytauri")
  )
  expect_equal(own$app$security$capabilities, generated$app$security$capabilities)
})

test_that("tauri.conf.json carries the cleaned product name", {
  expect_warning(
    name <- tauri_product_name('Sales: Q4 / "Ops"', "sales"),
    class = "shinytauri_product_name_changed"
  )
  out <- withr::local_tempdir()
  path <- write_tauri_conf(out, tauri_conf(name, "sales", "1.0.0", "com.shinytauri.sales", list(), "nsis"))
  conf <- jsonlite::read_json(path)
  expect_equal(conf$productName, "Sales Q4 “Ops”")
  expect_equal(conf$mainBinaryName, "sales")
})

test_that("installer.webview2 picks the install mode", {
  mode <- function(webview2) {
    demo_conf(list(installer = list(webview2 = webview2)), "nsis")$bundle$windows$webviewInstallMode
  }
  expect_equal(mode("download"), list(type = "downloadBootstrapper", silent = TRUE))
  expect_equal(mode("embed"), list(type = "embedBootstrapper", silent = TRUE))
  expect_equal(mode("offline"), list(type = "offlineInstaller", silent = TRUE))
  # Tauri's skip mode has no silent field.
  conf <- tauri_conf("Demo App", "demo-app", "1.0.0", "com.shinytauri.demo-app",
                     list(installer = list(webview2 = "skip")), "nsis")
  expect_equal(conf$bundle$windows$webviewInstallMode, list(type = "skip"))
})

test_that("an installer license file is found from src-tauri", {
  conf <- tauri_conf("Demo App", "demo-app", "1.0.0", "com.shinytauri.demo-app",
                     list(installer = list(license_file = "LICENSE.txt")), "nsis")
  expect_equal(conf$bundle$licenseFile, "../build/installer-license/license.txt")

  # The path leads to the copy that copy_installer_license() writes.
  license <- file.path(withr::local_tempdir(), "LICENSE.txt")
  writeLines("Terms of use", license)
  config <- list(installer = list(license_file = license))
  for (bundles in list("nsis", c("nsis", "msi"))) {
    out <- withr::local_tempdir()
    copy_installer_license(out, config, bundles)
    conf <- jsonlite::read_json(write_tauri_conf(out, demo_conf(config, bundles)))
    expect_true(file.exists(file.path(out, "src-tauri", conf$bundle$licenseFile)))
  }

  # No other bundle shows a license; a disk image would ask for agreement.
  expect_null(demo_conf(config, c("app", "dmg"))$bundle$licenseFile)
  expect_null(demo_conf(config, c("appimage", "deb", "rpm"))$bundle$licenseFile)
})

test_that("the generated Cargo.toml with the pinned Tauri is the repository's", {
  out <- withr::local_tempdir(); dir.create(file.path(out, "src-tauri"))
  expect_true(write_cargo_toml(out, "2.13.0"))
  expect_identical(readLines(file.path(out, "src-tauri", "Cargo.toml")),
                   readLines(system.file("tauri", "wrapper", "Cargo.toml", package = "shinytauri")))
  expect_true(file.exists(file.path(out, "src-tauri", "Cargo.lock")))
  expect_identical(md5(file.path(out, "src-tauri", "Cargo.lock")),
                   md5(system.file("tauri", "wrapper", "Cargo.lock", package = "shinytauri")))
  expect_match(readLines(file.path(out, "src-tauri", "Cargo.toml")), paste0('rust-version = "', RUST_MIN_VERSION, '"'), fixed = TRUE, all = FALSE)
})

test_that("the template declares the tray feature with an optional png", {
  out <- withr::local_tempdir()
  write_cargo_toml(out, "2.13.0")
  lines <- readLines(file.path(out, "src-tauri", "Cargo.toml"))
  expect_true('tray = ["tauri/tray-icon", "dep:png"]' %in% lines)
  expect_true('png = { version = "0.18", optional = true }' %in% lines)
})

test_that("another Tauri version gets no lock and an open tauri-build", {
  out <- withr::local_tempdir(); dir.create(file.path(out, "src-tauri"))
  expect_false(write_cargo_toml(out, "2.14.0"))
  lines <- readLines(file.path(out, "src-tauri", "Cargo.toml"))
  expect_true('tauri = { version = "=2.14.0", features = [] }' %in% lines)
  expect_true('tauri-build = { version = "2", features = [] }' %in% lines)
  expect_true('webkit2gtk = { version = "3", features = ["v2_40"] }' %in% lines)
  expect_false(file.exists(file.path(out, "src-tauri", "Cargo.lock")))
})

test_that("png_dimensions reads width and height", {
  expect_equal(png_dimensions(local_png_icon(512, 256)), c(width = 512, height = 256))
  expect_equal(png_dimensions(local_png_icon(512)), c(width = 512, height = 512))
})

test_that("png_dimensions is NA for a file that is not a PNG", {
  not_png <- c(width = NA_real_, height = NA_real_)
  expect_identical(png_dimensions(fs::path(withr::local_tempdir(), "missing.png")), not_png)
  expect_identical(png_dimensions(local_ico_icon(256)), not_png)
  short <- withr::local_tempfile(fileext = ".png")
  writeBin(as.raw(c(0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a)), short)
  expect_identical(png_dimensions(short), not_png)
})

test_that("write_tauri_icons runs cargo-tauri icon for a PNG, with --fit contain when it is not square", {
  out <- local_icon_project()
  rec <- local_cli_recorder()
  icons <- fs::path_abs(fs::path(out, "src-tauri", "icons"))

  square <- local_png_icon(1024)
  write_tauri_icons(out, square, list(), "cargo-tauri", verbose = FALSE)
  expect_length(rec$calls, 1)
  expect_equal(rec$calls[[1]]$cli, "cargo-tauri")
  expect_equal(rec$calls[[1]]$args, c("icon", fs::path_abs(square), "-o", icons))
  expect_equal(rec$calls[[1]]$project_dir, out)

  # validate_icon() has already warned that both are too small, before the
  # build; the icon set is still made from them, without a second warning.
  wide <- local_png_icon(512, 256)
  expect_no_warning(write_tauri_icons(out, wide, list(), "cargo-tauri", verbose = FALSE))
  expect_equal(rec$calls[[2]]$args, c("icon", fs::path_abs(wide), "-o", icons, "--fit", "contain"))
  small <- local_png_icon(512)
  expect_no_warning(write_tauri_icons(out, small, list(), "cargo-tauri", verbose = FALSE))
  expect_false("--fit" %in% rec$calls[[3]]$args)
})

test_that("write_tauri_icons gives cargo-tauri absolute paths, since it runs in src-tauri", {
  out <- local_icon_project()
  rec <- local_cli_recorder()
  dir <- withr::local_tempdir()
  fs::file_copy(local_png_icon(1024), file.path(dir, "logo.png"))
  withr::local_dir(dir)

  write_tauri_icons(out, "logo.png", list(), "cargo-tauri", verbose = FALSE)
  args <- rec$calls[[1]]$args
  expect_true(fs::is_absolute_path(args[2]))
  expect_equal(basename(args[2]), "logo.png")
  expect_true(file.exists(args[2]))
  expect_true(fs::is_absolute_path(args[4]))
})

test_that("write_tauri_icons expands ~ in the paths it gives cargo-tauri", {
  # processx runs cargo-tauri with no shell, so a `~` would reach it as a
  # folder name, and fs::path_abs() keeps a leading `~`. On Windows, R reads
  # its home from R_USER once per session, so HOME cannot move `~` there.
  skip_on_os("windows")
  home <- withr::local_tempdir()
  withr::local_envvar(HOME = home)
  rec <- local_cli_recorder()
  setup_tauri_project(file.path(home, "proj"), verbose = FALSE)
  fs::file_copy(local_png_icon(1024), file.path(home, "logo.png"))

  write_tauri_icons("~/proj", "~/logo.png", list(), "cargo-tauri", verbose = FALSE)
  args <- rec$calls[[1]]$args
  expect_false(grepl("~", args[2], fixed = TRUE))
  expect_true(file.exists(args[2]))
  expect_equal(args[2], as.character(fs::path_abs(file.path(home, "logo.png"))))
  expect_false(grepl("~", args[4], fixed = TRUE))
  expect_equal(args[4], as.character(fs::path_abs(file.path(home, "proj", "src-tauri", "icons"))))

  # An .icns or .ico given with `~` is copied as before.
  icns <- local_icns_icon("ic10")
  fs::file_copy(icns, file.path(home, "logo.icns"))
  write_tauri_icons("~/proj", "~/logo.icns", list(), "cargo-tauri", verbose = FALSE)
  expect_length(rec$calls, 1)
  expect_identical(md5(file.path(home, "proj", "src-tauri", "icons", "icon.icns")), md5(icns))
})

test_that("an icon of another format keeps the default icons", {
  out <- local_icon_project()
  rec <- local_cli_recorder()
  default_icns <- system.file("tauri", "wrapper", "icons", "icon.icns", package = "shinytauri")

  jpg <- withr::local_tempfile(fileext = ".jpg")
  writeBin(as.raw(1:16), jpg)
  expect_warning(validate_icon(jpg, "mac"), class = "shinytauri_icon_unsupported")
  expect_no_warning(write_tauri_icons(out, jpg, list(), "cargo-tauri", verbose = FALSE))
  expect_length(rec$calls, 0)
  expect_identical(md5(file.path(out, "src-tauri", "icons", "icon.icns")), md5(default_icns))

  # No icon at all keeps them too.
  write_tauri_icons(out, NULL, list(), "cargo-tauri", verbose = FALSE)
  expect_length(rec$calls, 0)
  expect_identical(md5(file.path(out, "src-tauri", "icons", "icon.icns")), md5(default_icns))
})

test_that("icns and ico files are used as given, and icons.mac and icons.win override", {
  out <- local_icon_project()
  rec <- local_cli_recorder()
  icons <- file.path(out, "src-tauri", "icons")

  icns <- local_icns_icon("ic10")
  write_tauri_icons(out, icns, list(), "cargo-tauri", verbose = FALSE)
  expect_length(rec$calls, 0)
  expect_identical(md5(file.path(icons, "icon.icns")), md5(icns))

  ico <- local_ico_icon(256)
  write_tauri_icons(out, ico, list(), "cargo-tauri", verbose = FALSE)
  expect_length(rec$calls, 0)
  expect_identical(md5(file.path(icons, "icon.ico")), md5(ico))

  win <- local_ico_icon(c(16, 256))
  mac <- local_icns_icon(c("ic09", "ic10"))
  write_tauri_icons(out, local_png_icon(1024), list(icons = list(win = win, mac = mac)),
                    "cargo-tauri", platform = c("mac", "win"), verbose = FALSE)
  expect_length(rec$calls, 1)
  expect_identical(md5(file.path(icons, "icon.ico")), md5(win))
  expect_identical(md5(file.path(icons, "icon.icns")), md5(mac))
})

test_that("icons.mac and icons.win of another format are not copied over the icon set", {
  out <- local_icon_project()
  local_cli_recorder()
  icons <- file.path(out, "src-tauri", "icons")
  before <- md5(file.path(icons, c("icon.icns", "icon.ico")))

  write_tauri_icons(out, NULL, list(icons = list(mac = local_png_icon(1024), win = local_png_icon(1024))),
                    "cargo-tauri", platform = c("mac", "win"), verbose = FALSE)
  expect_identical(md5(file.path(icons, c("icon.icns", "icon.ico"))), before)
})

test_that("icons.mac and icons.win are copied only for a build for that system", {
  out <- local_icon_project()
  local_cli_recorder()
  icons <- file.path(out, "src-tauri", "icons")
  before <- md5(file.path(icons, c("icon.icns", "icon.ico")))
  win <- local_ico_icon(256)
  mac <- local_icns_icon("ic10")
  config <- list(icons = list(win = win, mac = mac))

  write_tauri_icons(out, NULL, config, "cargo-tauri", platform = "linux", verbose = FALSE)
  expect_identical(md5(file.path(icons, c("icon.icns", "icon.ico"))), before)

  write_tauri_icons(out, NULL, config, "cargo-tauri", platform = "win", verbose = FALSE)
  expect_identical(md5(file.path(icons, c("icon.icns", "icon.ico"))), c(before[1], md5(win)))

  write_tauri_icons(out, NULL, config, "cargo-tauri", platform = "mac", verbose = FALSE)
  expect_identical(md5(file.path(icons, "icon.icns")), md5(mac))
})

test_that("a missing icons.mac or icons.win warns only for a build for that system", {
  out <- local_icon_project()
  local_cli_recorder()
  icons <- file.path(out, "src-tauri", "icons")
  before <- md5(file.path(icons, c("icon.icns", "icon.ico")))
  gone <- withr::local_tempdir()
  config <- list(icons = list(mac = file.path(gone, "app.icns"),
                              win = file.path(gone, "app.ico")))

  # A Linux build uses neither file, so it does not look for them.
  expect_no_warning(
    write_tauri_icons(out, NULL, config, "cargo-tauri", platform = "linux", verbose = FALSE)
  )

  cnd <- expect_warning(
    write_tauri_icons(out, NULL, config, "cargo-tauri", platform = "mac", verbose = FALSE),
    class = "shinytauri_config_file_not_found"
  )
  expect_match(conditionMessage(cnd), "icons.mac", fixed = TRUE)
  expect_match(conditionMessage(cnd), "app.icns", fixed = TRUE)
  expect_match(conditionMessage(cnd), "The macOS build uses the default icon instead.", fixed = TRUE)
  expect_identical(md5(file.path(icons, c("icon.icns", "icon.ico"))), before)

  # With an app icon, the build keeps the .ico made from it.
  cnd <- expect_warning(
    write_tauri_icons(out, local_png_icon(1024), config, "cargo-tauri",
                      platform = "win", verbose = FALSE),
    class = "shinytauri_config_file_not_found"
  )
  expect_match(conditionMessage(cnd), "icons.win", fixed = TRUE)
  expect_match(conditionMessage(cnd), "The Windows build uses the app icon instead.", fixed = TRUE)
})

test_that("run_tauri_cli runs in src-tauri", {
  rec <- new.env()
  mockery::stub(run_tauri_cli, "processx::run", function(...) {
    rec$args <- list(...)
    list(status = 0L, stdout = "", stderr = "")
  })
  out <- withr::local_tempdir()

  result <- withVisible(run_tauri_cli("cargo-tauri", c("icon", "logo.png"), out, verbose = FALSE))
  expect_false(result$visible)
  expect_equal(result$value$status, 0L)
  expect_equal(rec$args[[1]], "cargo-tauri")
  expect_equal(rec$args[[2]], c("icon", "logo.png"))
  expect_equal(fs::path(rec$args$wd), fs::path(file.path(out, "src-tauri")))
  expect_equal(rec$args$env, "current")
  expect_false(rec$args$echo)
  expect_false(rec$args$error_on_status)
})

test_that("run_tauri_cli stops on a failure", {
  mockery::stub(run_tauri_cli, "processx::run", function(...) {
    list(status = 1L, stdout = "", stderr = "boom")
  })
  err <- expect_error(
    run_tauri_cli("cargo-tauri", c("icon", "logo.png"), withr::local_tempdir(), verbose = FALSE),
    class = "shinytauri_tauri_cli_failed"
  )
  msg <- gsub("[[:space:]]+", " ", cli::ansi_strip(conditionMessage(err)))
  expect_match(msg, "boom", fixed = TRUE)
  expect_match(msg, "cargo-tauri icon logo.png", fixed = TRUE)
})

test_that("run_tauri_cli packs a failed AppImage once more, showing why it failed", {
  run <- function(second_status, args = c("build", "--bundles", "appimage", "--", "--locked"),
                  first = "Error failed to bundle project: `failed to run linuxdeploy`") {
    rec <- new.env()
    rec$args <- list()
    mockery::stub(run_tauri_cli, "processx::run", function(cli, args, ...) {
      rec$args <- c(rec$args, list(args))
      if (length(rec$args) == 1L) {
        list(status = 1L, stdout = "", stderr = first)
      } else {
        list(status = second_status, stdout = "",
             stderr = "failed to run linuxdeploy-x86_64.AppImage: ERROR: no space left")
      }
    })
    rec$value <- tryCatch(
      run_tauri_cli("cargo-tauri", args, withr::local_tempdir(), verbose = FALSE),
      shinytauri_tauri_cli_failed = function(cnd) cnd
    )
    rec
  }

  works <- run(0L)
  expect_equal(works$value$status, 0L)
  expect_equal(works$args[[2]],
               c("build", "--verbose", "--bundles", "appimage", "--", "--locked"))

  fails <- run(1L)
  expect_length(fails$args, 2L)
  expect_s3_class(fails$value, "shinytauri_tauri_cli_failed")
  expect_match(cli::ansi_strip(conditionMessage(fails$value)), "no space left", fixed = TRUE)

  # Any other failure stops at once.
  expect_length(run(0L, first = "error: could not compile `app`")$args, 1L)
})

test_that("run_tauri_cli makes a failed disk image once more", {
  busy <- paste0("Error failed to bundle project: error running bundle_dmg.sh: ",
                 "`failed to run bundle_dmg.sh: hdiutil: couldn't eject \"disk4\" - Resource busy`")
  run <- function(second_status, args = c("build", "--bundles", "app,dmg", "--", "--locked")) {
    rec <- new.env()
    rec$args <- list()
    mockery::stub(run_tauri_cli, "processx::run", function(cli, args, ...) {
      rec$args <- c(rec$args, list(args))
      list(status = if (length(rec$args) == 1L) 1L else second_status, stdout = "", stderr = busy)
    })
    rec$value <- tryCatch(
      run_tauri_cli("cargo-tauri", args, withr::local_tempdir(), verbose = FALSE),
      shinytauri_tauri_cli_failed = function(cnd) cnd
    )
    rec
  }

  works <- run(0L)
  expect_equal(works$value$status, 0L)
  # The message is complete without --verbose.
  expect_equal(works$args[[2]], works$args[[1]])

  fails <- run(1L)
  expect_length(fails$args, 2L)
  expect_s3_class(fails$value, "shinytauri_tauri_cli_failed")
  expect_match(cli::ansi_strip(conditionMessage(fails$value)), "Resource busy", fixed = TRUE)
})

test_that("run_tauri_cli shows only the last 20 lines of stderr, and none when it echoed them", {
  stderr <- paste(sprintf("err-%02d {x}", 1:25), collapse = "\n")
  mockery::stub(run_tauri_cli, "processx::run", function(...) {
    list(status = 101L, stdout = "", stderr = stderr)
  })
  err <- expect_error(
    run_tauri_cli("cargo-tauri", "build", withr::local_tempdir(), verbose = FALSE),
    class = "shinytauri_tauri_cli_failed"
  )
  msg <- cli::ansi_strip(conditionMessage(err))
  expect_match(msg, "err-06 {x}", fixed = TRUE)
  expect_match(msg, "err-25 {x}", fixed = TRUE)
  expect_no_match(msg, "err-05", fixed = TRUE)

  err <- expect_error(
    run_tauri_cli("cargo-tauri", "build", withr::local_tempdir(), verbose = TRUE),
    class = "shinytauri_tauri_cli_failed"
  )
  expect_no_match(cli::ansi_strip(conditionMessage(err)), "err-", fixed = TRUE)
})
