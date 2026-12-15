# Check the installers of a small app and their signatures, with the system's
# own tools: what they say, and that the app installs, starts and goes away.
#
# Usage, from the package root:
#
#   Rscript e2e-tests/installers.R [options]
#
# Options:
#   --project <dir>          check this project, version 1.0.0 of the test app
#                            from `update.R --builds`, signed when a
#                            signer.json is beside it. By default the app is
#                            built here, signed with a certificate or key made
#                            for the run
#   --strategy <strategy>    the strategy to build with (default bundled on
#                            macOS, which also signs its R, and shinylive,
#                            which needs no R, on Windows and Linux). A
#                            bundled app starts without this R's libraries,
#                            so it must find its packages in its own
#   --app <dir>              the app to build (default e2e-tests/r-min), such
#                            as e2e-tests/py-min
#   --out <dir>              where the app's output goes (default
#                            smoke-out/installers)
#   --timeout <s>            the limit for each wait (default 300)
#
# On Linux the deb is installed with sudo and apt-get, and an rpm is only
# read: rpm-fedora.sh installs it in a container. On Windows both installers
# run silently. So use the two systems only on a machine made for tests. On
# macOS the app goes into a temporary folder, and the certificate into the
# build's temporary keychain.
#
# Each check prints `SMOKE PASS <check>` or `SMOKE FAIL <check>: <reason>`,
# also to $GITHUB_STEP_SUMMARY when that is set. An app that does not install,
# start or go away also prints its log and output, the open windows and what
# the installer wrote. The script quits with status 1 after any failure.

pkgload::load_all(quiet = TRUE)
for (lib in c("smoke-lib.R", "installed-lib.R", "update-lib.R")) {
  source(file.path("e2e-tests", lib))
}

VERSION <- "1.0.0"
IDENTIFIER <- paste0("com.shinytauri.", TEST_SLUG)

os <- detect_current_platform()
opts <- script_args(commandArgs(trailingOnly = TRUE), list(
  project = "", strategy = if (os == "mac") "bundled" else "shinylive",
  app = file.path("e2e-tests", "r-min"),
  out = file.path("smoke-out", "installers"), timeout = 300
))
dir.create(opts$out, recursive = TRUE, showWarnings = FALSE)
# A Python app's log names no R.
r_app <- file.exists(file.path(opts$app, "app.R"))
out <- normalizePath(opts$out)
root <- tempfile("shinytauri-installers-")
dir.create(root, mode = "0700")
root <- normalizePath(root)
keychains <- if (os == "mac") tool_lines("security", c("list-keychains", "-d", "user"))

if (!nzchar(opts$project)) {
  # No update is offered at this address. The setting makes the update files.
  key <- file.path(root, "update.key")
  pubkey <- generate_update_keys(key, password = TEST_PASSWORD, verbose = FALSE)
  build <- function(sign) {
    signer <- if (sign) make_signer(os, file.path(root, "signer"))
    project <- build_test_app(
      file.path(root, VERSION), VERSION, os, opts$strategy, sign = sign,
      updates = list(provider = "generic", url = "http://127.0.0.1:9/",
                     pubkey = pubkey, check_on_startup = FALSE),
      env = c(update_key_env(key), signer$env), source = opts$app
    )
    list(project = project, signer = signer)
  }
  built <- first_that_works(list(
    "the app builds, signed" = function() build(TRUE),
    "the app builds" = function() build(FALSE)
  ))
  if (is.null(built$value)) {
    unlink(root, recursive = TRUE)
    quit(status = 1L)
  }
  project <- built$value$project
  signer <- built$value$signer
} else {
  stop_unless(dir.exists(file.path(opts$project, "dist")),
              paste("No built project in", opts$project))
  project <- normalizePath(opts$project)
  signer <- read_signer(dirname(dirname(project)))
  built <- list(passed = logical())
}
if (is.null(signer)) note("the app is not signed, so no signature of it is checked")
signed <- function(file) if (!is.null(signer)) expect_signed(file, signer, os)

must_equal <- function(found, wanted, what) {
  must_match(stats::setNames(list(found), what), stats::setNames(list(wanted), what))
}
must_list <- function(files, wanted) {
  missing <- setdiff(wanted, files)
  stop_unless(length(missing) == 0L, paste("Not in the installer:",
                                           paste(missing, collapse = ", ")))
}

# Two files that a deb and an rpm install.
installed_files <- c(file.path("/usr/bin", TEST_SLUG),
                     file.path("/usr/lib", TEST_NAME, "resources", "shinytauri.json"))

# Installs from `installer`, runs `body` on the copy, starts it until its
# window has the app's page, and removes it. Each step runs although another
# one failed, except that nothing follows a failed installation.
starts <- function(installer, body = function(copy) NULL) {
  function() {
    copy <- app_copy(project, installer, file.path(root, installer), out, os,
                     opts$timeout)
    tryCatch({
      explained(copy, install_app)
      try_each(list(body, function(copy) {
        mark <- start_as(copy, VERSION, libraries = opts$strategy != "bundled")
        if (os == "mac" && opts$strategy == "bundled" && r_app) {
          wait_line(copy, mark, "runtime_found: Found bundled R$")
        }
        show_log(copy, mark)
      }, function(copy) {
        end_app(copy)
        remove_app(copy)
      }), function(step) explained(copy, step))
    }, error = function(e) {
      clear_app(copy)
      stop(e)
    })
  }
}

checks <- switch(os,
  mac = list(
    "each program in the app is signed" = function() {
      app <- dist_file(project, ".app")
      signed(app)
      programs <- find_macho_files(app)$path
      note(length(programs), " programs and libraries in the app")
      try_each(programs, signed)
    },
    "the disk image holds the app" = function() {
      image <- dist_file(project, ".dmg")
      run_tool("hdiutil", c("verify", image))
      place <- file.path(root, "image")
      dir.create(place)
      run_tool("hdiutil", c("attach", "-nobrowse", "-readonly", "-mountpoint",
                            place, image))
      # Something of the system can still read the new volume for a moment.
      on.exit(wait_for("The disk image's end", function() {
        ran <- processx::run("hdiutil", c("detach", place), error_on_status = FALSE)
        if (ran$status != 0L) note("hdiutil detach: ", trimws(ran$stderr))
        ran$status == 0L
      }, 60), add = TRUE)
      stop_unless(identical(file_sums(file.path(place, paste0(TEST_NAME, ".app"))),
                            file_sums(dist_file(project, ".app"))),
                  "The app in the disk image is another one")
    },
    "the update file holds the signed app" = function() {
      place <- file.path(root, "update")
      dir.create(place)
      run_tool("tar", c("-xzf", update_file(project, "app"), "-C", place))
      signed(list.files(place, pattern = "[.]app$", full.names = TRUE))
    },
    "the app starts" = starts("app"),
    "the keychain search list is as it was" = function() {
      must_equal(tool_lines("security", c("list-keychains", "-d", "user")),
                 keychains, "The list")
    }
  ),
  linux = list(
    "the AppImage is signed" = function() signed(dist_file(project, ".AppImage")),
    "the deb says what it installs" = function() {
      deb <- dist_file(project, ".deb")
      field <- function(name) trimws(run_tool("dpkg-deb", c("--field", deb, name)))
      wanted <- list(Package = TEST_SLUG, Version = VERSION, Architecture = "amd64")
      all_of(
        function() must_match(lapply(stats::setNames(nm = names(wanted)), field), wanted),
        function() stop_unless(startsWith(field("Maintainer"), TEST_PUBLISHER),
                               paste("Maintainer is", field("Maintainer"))),
        function() {
          needs <- sub(" .*$", "", strsplit(field("Depends"), ", *")[[1]])
          stop_unless(all(c("libwebkit2gtk-4.1-0", "libgtk-3-0") %in% needs),
                      paste("Depends is", field("Depends")))
        },
        function() {
          # The path is the sixth column and may hold spaces.
          listed <- tool_lines("dpkg-deb", c("--contents", deb))
          must_list(sub("^([^ ]+ +){5}([.]?/)?", "/", listed), installed_files)
        }
      )
    },
    "the deb installs, starts and goes away" = starts("deb", function(copy) {
      shown <- run_tool("dpkg-query", c("--show", "--showformat",
                                        "${Version} ${db:Status-Status}", TEST_SLUG))
      must_equal(shown, paste(VERSION, "installed"), "The package")
    }),
    "the rpm is signed" = function() signed(dist_file(project, ".rpm")),
    "the rpm says what it installs" = function() {
      rpm <- dist_file(project, ".rpm")
      field <- function(name) {
        run_tool("rpm", c("--query", "--package", "--queryformat",
                          paste0("%{", name, "}"), rpm))
      }
      wanted <- list(NAME = TEST_SLUG, VERSION = VERSION, RELEASE = "1",
                     ARCH = "x86_64", URL = "https://example.org/")
      # Tauri gets no license for an rpm: the setting is for Windows.
      note("the rpm's License is '", field("LICENSE"), "'")
      all_of(
        function() must_match(lapply(stats::setNames(nm = names(wanted)), field), wanted),
        function() {
          needs <- tool_lines("rpm", c("--query", "--package", "--requires", rpm))
          stop_unless(any(grepl("webkit2gtk", needs)) && any(grepl("gtk3|libgtk-3", needs)),
                      paste("The rpm requires", paste(needs, collapse = ", ")))
        },
        function() {
          must_list(tool_lines("rpm", c("--query", "--package", "--list", rpm)),
                    installed_files)
        }
      )
    }
  ),
  win = list(
    "the signing script works outside PowerShell 7" = function() {
      own <- make_signer(os, file.path(root, "own-signer"))
      file <- file.path(root, "Rscript.exe")
      file.copy(file.path(R.home("bin"), "Rscript.exe"), file)
      script <- system.file("tauri", "sign-windows.ps1", package = "shinytauri")
      # Without the variable, Windows PowerShell finds its own modules.
      withr::with_envvar(c(own$env, PSModulePath = NA), {
        run_tool("powershell.exe", c(
          "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass",
          "-File", normalizePath(script), file
        ), env = c("current", resolve_windows_signing(default_config())$env,
                   SHINYTAURI_SIGN_DESCRIPTION = TEST_NAME))
      })
      expect_signed(file, own, os)
    },
    "the setup is signed" = function() signed(dist_file(project, "-setup.exe")),
    "the setup installs, starts and goes away" = starts("nsis", function(copy) {
      all_of(
        function() signed(copy$program),
        function() signed(file.path(copy$path, "uninstall.exe", fsep = "\\")),
        function() must_equal(windows_info("program", copy$program)$version, VERSION,
                              "The program's version"),
        function() expect_installed(copy, "HKCU:\\Software")
      )
    }),
    "the msi is signed" = function() signed(dist_file(project, ".msi")),
    "the msi says what it installs" = function() {
      msi <- dist_file(project, ".msi")
      shown <- windows_info("msi", normalizePath(msi))
      found <- shown$properties
      found$UpgradeCode <- toupper(gsub("[{}]", "", found$UpgradeCode))
      all_of(
        function() must_match(found, list(
          ProductName = TEST_NAME, ProductVersion = VERSION,
          Manufacturer = TEST_PUBLISHER, UpgradeCode = toupper(uuid_v5(IDENTIFIER))
        )),
        function() stop_unless(grepl(license_rtf(TEST_LICENSE), shown$license, fixed = TRUE),
                               paste("The license is", shown$license))
      )
    },
    "the msi installs, starts and goes away" = starts("msi", function(copy) {
      all_of(function() signed(copy$program),
             function() expect_installed(copy, "HKLM:\\Software"))
    })
  )
)
# Without a signature these have nothing to check.
if (is.null(signer)) checks <- checks[!endsWith(names(checks), " signed")]

# The app's one entry in the list of installed apps, under `place`.
expect_installed <- function(copy, place) {
  apps <- windows_info("installed", TEST_NAME, TEST_PUBLISHER)$apps
  stop_unless(is.data.frame(apps) && nrow(apps) == 1L,
              "The app is not in the list of installed apps once")
  apps$folder <- tolower(apps$folder)
  must_match(apps, list(place = place, version = VERSION, publisher = TEST_PUBLISHER,
                        folder = tolower(copy$path)))
}

passed <- without_webkit_folders(os, function() {
  mapply(check, names(checks), checks)
})
unlink(root, recursive = TRUE)
quit(status = if (all(built$passed, passed)) 0L else 1L)
