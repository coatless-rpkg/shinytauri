# The installers a build makes: the default ones and those of build.formats,
# and the settings that only some of them can use.

formats_config <- function(formats, ...) {
  list(build = list(formats = formats), ...)
}

build_call <- function(rec) {
  Filter(function(call) call$args[[1]] == "build", rec$calls)[[1]]
}

# --- The list of bundles ---

test_that("build.formats adds each system's own formats to its defaults", {
  config <- formats_config(c("deb", "msi", "rpm"))
  expect_equal(build_bundles("mac", config), c("app", "dmg"))
  expect_equal(build_bundles("win", config), c("nsis", "msi"))
  expect_equal(build_bundles("linux", config), c("appimage", "deb", "rpm"))

  expect_equal(build_bundles("linux"), "appimage")
  expect_equal(build_bundles("win", formats_config(c("msi", "msi"))), c("nsis", "msi"))
  expect_equal(build_bundles(c("mac", "win"), config), c("app", "dmg", "nsis", "msi"))
})

test_that("every format has a folder and a file name of its own", {
  kinds <- unlist(lapply(c("mac", "win", "linux"), build_bundles,
                         config = formats_config(names(EXTRA_FORMATS))))
  expect_setequal(kinds, c("app", "dmg", "nsis", "msi", "appimage", "deb", "rpm"))
  folders <- vapply(kinds, bundle_folder, character(1))
  expect_false(anyDuplicated(folders) > 0)

  # The package, but not its signature or the folder it was made in.
  expect_match("Demo App_1.0.0_amd64.deb", bundle_pattern("deb"))
  expect_match("Demo App-1.0.0-1.x86_64.rpm", bundle_pattern("rpm"))
  expect_match("Demo App_1.0.0_x64_en-US.msi", bundle_pattern("msi"))
  expect_no_match("Demo App_1.0.0_amd64.deb.sig", bundle_pattern("deb"))
  expect_no_match("Demo App_1.0.0_amd64", bundle_pattern("deb"))
})

# --- The build.formats setting ---

test_that("build.formats drops unknown names with a warning", {
  read <- function(formats) validate_config(formats_config(formats))$build$formats
  expect_null(default_config()$build$formats)
  expect_no_warning(expect_equal(read(c("deb", "msi")), c("deb", "msi")))
  expect_no_warning(expect_equal(read(list("rpm", "rpm")), "rpm"))
  expect_no_warning(expect_null(read(list())))

  cnd <- expect_warning(formats <- read(c("msi", "pacman")), class = "shinytauri_invalid_format")
  expect_equal(formats, "msi")
  expect_match(conditionMessage(cnd), "pacman", fixed = TRUE)
  # A default bundle is no extra format, and a map is no list of names.
  for (bad in list("nsis", list(deb = TRUE), 1)) {
    expect_warning(expect_null(read(bad)), class = "shinytauri_invalid_format")
  }
})

test_that("build.formats is read from the file", {
  dir <- withr::local_tempdir()
  path <- file.path(dir, "_shinytauri.yml")
  writeLines(c("build:", "  formats: [deb, msi]"), path)
  expect_no_warning(expect_equal(read_config(dir)$build$formats, c("deb", "msi")))
  writeLines(c("build:", "  formats: rpm"), path)
  expect_no_warning(expect_equal(read_config(dir)$build$formats, "rpm"))
})

# --- Fake builds ---

test_that("a Linux build adds the deb and the rpm to the AppImage", {
  app <- local_stub_app(); out <- file.path(withr::local_tempdir(), "tauri-app")
  rec <- local_fake_tauri_build(platform = "linux", arch = "x64")
  build_tauri_app(app, out, app_name = "Demo App", runtime_strategy = "system",
                  config = formats_config(c("deb", "rpm", "msi")), verbose = FALSE)

  args <- build_call(rec)$args
  expect_equal(args[[which(args == "--bundles") + 1L]], "appimage,deb,rpm")
  conf <- jsonlite::read_json(file.path(out, "src-tauri", "tauri.conf.json"))
  expect_equal(unlist(conf$bundle$targets), c("appimage", "deb", "rpm"))
  expect_setequal(list.files(file.path(out, "dist")),
                  c("Demo App_1.0.0_amd64.AppImage", "Demo App_1.0.0_amd64.deb",
                    "Demo App-1.0.0-1.x86_64.rpm"))
})

test_that("a Windows build adds the msi to the NSIS installer", {
  app <- local_stub_app(); out <- file.path(withr::local_tempdir(), "tauri-app")
  rec <- local_fake_tauri_build(platform = "win", arch = "x64")
  build_tauri_app(app, out, app_name = "Demo App", runtime_strategy = "system",
                  config = formats_config(c("deb", "msi")), verbose = FALSE)

  args <- build_call(rec)$args
  expect_equal(args[[which(args == "--bundles") + 1L]], "nsis,msi")
  expect_setequal(list.files(file.path(out, "dist")),
                  c("Demo App_1.0.0_x64-setup.exe", "Demo App_1.0.0_x64_en-US.msi"))
})

test_that("a macOS build leaves out the other systems' formats and says so", {
  app <- local_stub_app(); out <- file.path(withr::local_tempdir(), "tauri-app")
  license <- file.path(app, "LICENSE.txt")
  writeLines("Terms of use", license)
  rec <- local_fake_tauri_build()
  config <- formats_config(c("deb", "msi"),
                           installer = list(per_machine = TRUE, license_file = license))
  msgs <- testthat::capture_messages(expect_no_warning(
    build_tauri_app(app, out, app_name = "Demo App", runtime_strategy = "system",
                    config = config, verbose = TRUE)
  ))
  expect_true(any(grepl("build.formats", msgs, fixed = TRUE) & grepl("msi", msgs, fixed = TRUE)))

  args <- build_call(rec)$args
  expect_equal(args[[which(args == "--bundles") + 1L]], "app,dmg")
  conf <- jsonlite::read_json(file.path(out, "src-tauri", "tauri.conf.json"))
  expect_null(conf$bundle$licenseFile)
  expect_named(conf$bundle$windows, "webviewInstallMode")
  expect_false(dir.exists(file.path(out, "build")))
})

test_that("a build without one of its formats stops and names it", {
  out <- withr::local_tempdir()
  fs::dir_create(fs::path(out, "dist"))
  check <- function(...) validate_build_output(out, c(...))
  file.create(file.path(out, "dist", "Demo_1.0.0_amd64.AppImage"))
  expect_no_error(check("appimage"))
  cnd <- expect_error(check("appimage", "deb", "rpm"), class = "shinytauri_build_output_missing")
  expect_match(conditionMessage(cnd), "deb", fixed = TRUE)
  expect_match(conditionMessage(cnd), "rpm", fixed = TRUE)
  expect_no_match(conditionMessage(cnd), "appimage", fixed = TRUE)

  # A build for several architectures has a folder for each.
  fs::dir_create(fs::path(out, "dist", "x86_64-unknown-linux-gnu"))
  for (file in c("Demo_1.0.0_amd64.deb", "Demo-1.0.0-1.x86_64.rpm")) {
    file.create(file.path(out, "dist", "x86_64-unknown-linux-gnu", file))
  }
  expect_no_error(check("appimage", "deb", "rpm"))
})

# --- The NSIS and msi settings ---

test_that("installer.per_machine picks the install mode of the NSIS installer", {
  windows <- function(per_machine, bundles = "nsis") {
    tauri_conf("Demo App", "demo-app", "1.0.0", "com.example.demo",
               list(installer = list(per_machine = per_machine)), bundles)$bundle$windows
  }
  expect_equal(windows(TRUE)$nsis$installMode, "perMachine")
  expect_equal(windows(FALSE)$nsis$installMode, "currentUser")
  expect_null(windows(NULL)$nsis$installMode)
  expect_null(windows(TRUE, c("app", "dmg"))$nsis)
})

test_that("the NSIS installer and its uninstaller show the app's icon", {
  nsis <- function(bundles) {
    tauri_conf("Demo App", "demo-app", "1.0.0", "com.example.demo", list(), bundles)$bundle$windows$nsis
  }
  # The icon set's own .ico, which the app icon or icons.win replaces.
  icons <- list(installerIcon = "icons/icon.ico", uninstallerIcon = "icons/icon.ico")
  expect_equal(nsis("nsis"), icons)
  expect_equal(nsis(c("nsis", "msi")), icons)
  expect_null(nsis("msi"))
  expect_null(nsis(c("app", "dmg")))
})

test_that("an msi gets an upgrade code from the identifier, whatever the app's name", {
  code <- function(name, identifier, bundles = c("nsis", "msi")) {
    tauri_conf(name, "demo-app", "1.0.0", identifier, list(), bundles)$bundle$windows$wix$upgradeCode
  }
  expect_equal(code("Demo App", "com.example.demo"), code("New Name", "com.example.demo"))
  expect_false(code("Demo App", "com.example.demo") == code("Demo App", "com.example.other"))
  expect_null(code("Demo App", "com.example.demo", "nsis"))
})

test_that("uuid_v5 makes a name-based UUID", {
  # The example of RFC 9562, appendix A.4.
  expect_equal(uuid_v5("www.example.com"), "2ed6657d-e927-568b-95e1-2665a8aea6a2")
})

test_that("one_click: true and a fixed install folder warn that they do nothing", {
  check <- function(...) validate_config(list(installer = list(...)))
  expect_null(default_config()$installer$one_click)
  expect_warning(check(one_click = TRUE), class = "shinytauri_installer_key_ignored")
  expect_warning(check(allow_to_change_installation_directory = FALSE),
                 class = "shinytauri_installer_key_ignored")
  expect_no_warning(check(one_click = FALSE, allow_to_change_installation_directory = TRUE))
  # The directory page does not depend on one_click.
  expect_no_error(check(allow_to_change_installation_directory = TRUE))
})

# --- What an installer cannot hold ---

test_that("an msi stops on a version that Windows Installer cannot hold", {
  check <- function(version, bundles = c("nsis", "msi")) {
    check_msi_limits(bundles, "Demo App", list(app = list(version = version)))
  }
  for (good in c("1", "255.255.65535", "1.0.0-5", "1.0.0+65535", "1.0.0-beta.1+7")) {
    expect_no_error(check(good))
  }
  for (bad in c("256.0.0", "2026.1.0", "1.256.0", "1.0.65536", "1.0.0-beta.1", "1.0.0-65536",
                "1.0.0+65536", "1.0.0-5+abc")) {
    expect_error(check(bad), class = "shinytauri_msi_version")
    expect_no_error(check(bad, "nsis"))
  }
})

test_that("an msi stops on text outside Windows code page 1252", {
  check <- function(app_name = "Demo App", ..., bundles = c("nsis", "msi")) {
    check_msi_limits(bundles, app_name, list(app = list(...)))
  }
  expect_no_error(check("Caf\u00e9 \u201cQ3\u201d \u2019 \u20ac \u2013 \u0178"))
  cnd <- expect_error(check("\u58f2\u4e0a Demo"), class = "shinytauri_msi_text")
  expect_match(conditionMessage(cnd), "\u58f2", fixed = TRUE)
  expect_no_error(check("\u58f2\u4e0a Demo", bundles = "nsis"))
  expect_error(check(author = "\u0141ukasz"), class = "shinytauri_msi_text")
  expect_error(check(homepage = "https://\u4f8b.example"), class = "shinytauri_msi_text")
  # No msi holds the description.
  expect_no_error(check(description = "\u58f2\u4e0a"))
})

test_that("an msi stops on text that would break Tauri's WiX file", {
  check <- function(app_name = "Demo App", ..., bundles = c("nsis", "msi")) {
    check_msi_limits(bundles, app_name, list(app = list(...)))
  }
  cnd <- expect_error(check("R&D Dashboard"), class = "shinytauri_msi_text")
  expect_match(conditionMessage(cnd), "app name", fixed = TRUE)
  expect_no_error(check("R&D Dashboard", bundles = "nsis"))
  # The product name loses these two.
  expect_no_error(check("Demo <\"App\">"))
  for (bad in c("Smith & Sons", "\"Smith\"")) {
    expect_error(check(author = bad), class = "shinytauri_msi_text")
  }
  for (bad in c("https://example.org/?a=1&b=2", "https://example.org/<x")) {
    expect_error(check(homepage = bad), class = "shinytauri_msi_text")
  }
  expect_no_error(check(author = "Smith's Sons", homepage = "https://example.org/?a=1"))
})

test_that("the msi limits are checked before anything is written", {
  app <- local_stub_app(); out <- file.path(withr::local_tempdir(), "out")
  local_fake_tauri_build(platform = "win", arch = "x64")
  local_no_r_lookup()
  config <- formats_config("msi", app = list(version = "2026.1.0"))
  expect_error(build_tauri_app(app, out, runtime_strategy = "system", config = config,
                               verbose = FALSE),
               class = "shinytauri_msi_version")
  expect_false(dir.exists(out))

  # export() checks before it converts the app, and only when it builds.
  writeLines(c("app:", "  version: \"2026.1.0\"", "build:", "  formats: [msi]"),
             file.path(app, "_shinytauri.yml"))
  local_mocked_bindings(convert_shiny_to_shinylive = function(...) stop("converted"))
  expect_error(export(app, out, verbose = FALSE), class = "shinytauri_msi_version")
  expect_false(dir.exists(out))
  expect_error(export(app, out, build = FALSE, verbose = FALSE), "converted")
})

test_that("per_machine: false warns when an msi is built", {
  warn <- function(per_machine, bundles) {
    warn_installer_settings(bundles, "Demo App", list(installer = list(per_machine = per_machine)))
  }
  expect_warning(warn(FALSE, c("nsis", "msi")), class = "shinytauri_msi_per_machine")
  expect_no_warning(warn(NULL, c("nsis", "msi")))
  expect_no_warning(warn(TRUE, c("nsis", "msi")))
  expect_no_warning(warn(FALSE, "nsis"))
})

test_that("a name with letters outside ASCII warns when a deb or an rpm is built", {
  warn <- function(name, bundles) warn_installer_settings(bundles, name, list())
  for (format in c("deb", "rpm")) {
    expect_warning(warn("Caf\u00e9", c("appimage", format)), class = "shinytauri_linux_package_name")
  }
  expect_no_warning(warn("Caf\u00e9", "appimage"))
  # Tauri turns punctuation into hyphens.
  expect_no_warning(warn("Bob\u2019s App \u2013 2", c("appimage", "deb")))
})

test_that("an HTML license warns when a Windows installer shows it", {
  warn <- function(file, bundles) {
    warn_installer_settings(bundles, "Demo App", list(installer = list(license_file = file)))
  }
  expect_warning(warn("terms.html", "nsis"), class = "shinytauri_license_html")
  expect_warning(warn("TERMS.HTM", c("nsis", "msi")), class = "shinytauri_license_html")
  expect_no_warning(warn("terms.txt", "nsis"))
  expect_no_warning(warn("terms.html", c("app", "dmg")))
})

test_that("a build warns about its installers once", {
  app <- local_stub_app(); out <- file.path(withr::local_tempdir(), "tauri-app")
  local_fake_tauri_build(platform = "win", arch = "x64")
  config <- formats_config("msi", installer = list(per_machine = FALSE))
  seen <- mockery::mock()
  withCallingHandlers(
    build_tauri_app(app, out, runtime_strategy = "system", config = config, verbose = FALSE),
    shinytauri_msi_per_machine = function(w) {
      seen()
      invokeRestart("muffleWarning")
    }
  )
  mockery::expect_called(seen, 1)
})

test_that("app_check reports what the installers cannot hold", {
  local_no_tauri_lookup()
  local_tauri_toolchain_ok()
  app <- local_stub_app()
  writeLines(c("app:", "  name: \"Caf\u00e9\"", "  version: \"2026.1.0\"",
               "build:", "  formats: [deb, msi]",
               "installer:", "  per_machine: false"),
             file.path(app, "_shinytauri.yml"), useBytes = TRUE)
  check <- function(platform) {
    res <- app_check(app, platform = platform, verbose = FALSE)
    list(version = any(grepl("app.version", res$errors, fixed = TRUE)),
         per_machine = any(grepl("installer.per_machine", res$warnings, fixed = TRUE)),
         name = any(grepl("Caf\u00e9", res$warnings, fixed = TRUE)))
  }
  expect_equal(check("win"), list(version = TRUE, per_machine = TRUE, name = FALSE))
  expect_equal(check("linux"), list(version = FALSE, per_machine = FALSE, name = TRUE))
  expect_equal(check("mac"), list(version = FALSE, per_machine = FALSE, name = FALSE))
})

# --- A failed msi ---

test_that("a failed light.exe gets a hint that fits its message", {
  fail <- function(stderr, bundles = "nsis,msi") {
    mockery::stub(run_tauri_cli, "processx::run", function(...) {
      list(status = 1L, stdout = "", stderr = stderr)
    })
    cnd <- expect_error(
      run_tauri_cli("cargo-tauri", c("build", "--bundles", bundles), withr::local_tempdir(),
                    verbose = FALSE),
      class = "shinytauri_tauri_cli_failed"
    )
    gsub("[[:space:]]+", " ", cli::ansi_strip(conditionMessage(cnd)))
  }
  ice <- "failed to bundle project `failed to run C:\\WixTools-3.14.1\\light.exe: light.exe : error LGHT0217`"
  expect_match(fail(ice), "VBSCRIPT", fixed = TRUE)
  expect_no_match(fail(ice, "nsis"), "VBSCRIPT", fixed = TRUE)
  expect_no_match(fail("error: could not compile `app`"), "VBSCRIPT", fixed = TRUE)

  text <- fail(sub("LGHT0217", "LGHT0311", ice, fixed = TRUE))
  expect_match(text, "1252", fixed = TRUE)
  expect_no_match(text, "VBSCRIPT", fixed = TRUE)
})

# --- sitrep ---

test_that("windows_installer_tools finds makensis, the downloads and VBScript", {
  root <- withr::local_tempdir()
  withr::local_envvar(LOCALAPPDATA = file.path(root, "local"), SystemRoot = file.path(root, "win"),
                      NSIS_PATH = NA, PATH = file.path(root, "empty"))
  expect_equal(windows_installer_tools(),
               list(makensis = NULL, nsis = FALSE, wix = FALSE, vbscript = FALSE))

  for (dir in c("local/tauri/NSIS-3.13", "local/tauri/WixTools-3.14.1", "win/System32", "nsis")) {
    dir.create(file.path(root, dir), recursive = TRUE)
  }
  file.create(file.path(root, "win", "System32", "vbscript.dll"))
  file.create(file.path(root, "nsis", "makensis.exe"))
  withr::local_envvar(NSIS_PATH = file.path(root, "nsis"))
  found <- windows_installer_tools()
  expect_same_path(found$makensis, file.path(root, "nsis", "makensis.exe"))
  expect_equal(found[c("nsis", "wix", "vbscript")], list(nsis = TRUE, wix = TRUE, vbscript = TRUE))
})

test_that("sitrep_tauri_build_tools describes the installer tools on Windows", {
  local_host("win", "x64")
  local_mocked_bindings(
    find_msvc = function(...) "C:\\BuildTools",
    webview2_version = function() "131.0.2903.112",
    windows_installer_tools = function() {
      list(makensis = NULL, nsis = FALSE, wix = FALSE, vbscript = FALSE)
    }
  )
  msgs <- testthat::capture_messages(res <- sitrep_tauri_build_tools())
  # Only an msi needs WiX and VBScript, so nothing here is an issue.
  expect_length(res$issues, 0)
  expect_length(res$recommendations, 0)
  expect_false(res$tools$installers$vbscript)
  for (what in c("NSIS", "WiX", "VBScript")) {
    expect_true(any(grepl(what, msgs, fixed = TRUE)), info = what)
  }

  local_mocked_bindings(windows_installer_tools = function() {
    list(makensis = "C:/nsis/makensis.exe", nsis = TRUE, wix = TRUE, vbscript = TRUE)
  })
  msgs <- testthat::capture_messages(sitrep_tauri_build_tools())
  expect_true(any(grepl("makensis.exe", msgs, fixed = TRUE)))
})
