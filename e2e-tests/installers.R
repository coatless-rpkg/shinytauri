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
#                            which needs no R, on Windows and Linux)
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
# also to $GITHUB_STEP_SUMMARY when that is set. The script quits with status
# 1 after any failure.

pkgload::load_all(quiet = TRUE)
for (lib in c("smoke-lib.R", "installed-lib.R", "update-lib.R")) {
  source(file.path("e2e-tests", lib))
}

VERSION <- "1.0.0"
IDENTIFIER <- paste0("com.shinytauri.", TEST_SLUG)

os <- detect_current_platform()
opts <- script_args(commandArgs(trailingOnly = TRUE), list(
  project = "", strategy = if (os == "mac") "bundled" else "shinylive",
  out = file.path("smoke-out", "installers"), timeout = 300
))
dir.create(opts$out, recursive = TRUE, showWarnings = FALSE)
out <- normalizePath(opts$out)
root <- tempfile("shinytauri-installers-")
dir.create(root, mode = "0700")
root <- normalizePath(root)
keychains <- if (os == "mac") tool_lines("security", c("list-keychains", "-d", "user"))

if (!nzchar(opts$project)) {
  # No update is offered at this address. The setting makes the update files.
  key <- file.path(root, "update.key")
  pubkey <- generate_update_keys(key, password = TEST_PASSWORD, verbose = FALSE)
  signer <- make_signer(os, file.path(root, "signer"))
  project <- build_test_app(
    file.path(root, VERSION), VERSION, os, opts$strategy, sign = TRUE,
    updates = list(provider = "generic", url = "http://127.0.0.1:9/",
                   pubkey = pubkey, check_on_startup = FALSE),
    env = c(update_key_env(key), signer$env)
  )
} else {
  project <- normalizePath(opts$project)
  signer <- read_signer(dirname(dirname(project)))
}
signed <- function(file) if (!is.null(signer)) expect_signed(file, signer, os)

must_equal <- function(found, wanted, what) {
  stop_unless(identical(found, wanted), sprintf(
    "%s is '%s', not '%s'", what, paste(found, collapse = ", "),
    paste(wanted, collapse = ", ")
  ))
}
must_list <- function(files, wanted) {
  missing <- setdiff(wanted, files)
  stop_unless(length(missing) == 0L, paste("Not in the installer:",
                                           paste(missing, collapse = ", ")))
}

# Installs from `installer`, runs `body` on the copy, starts it until its
# server is ready, and removes it.
starts <- function(installer, body = function(copy) NULL) {
  function() {
    copy <- install_app(project, installer, file.path(root, installer), os,
                        opts$timeout)
    tryCatch({
      body(copy)
      from <- start_as(copy, file.path(out, paste0(installer, ".out")), VERSION)
      if (os == "mac" && opts$strategy == "bundled") {
        wait_line(copy, from, "runtime_found: Found bundled R$")
      }
    }, finally = {
      end_app(copy)
      note("the app's log:\n", paste0("    ", app_log(copy$home), collapse = "\n"))
      remove_app(copy)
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
      for (file in programs) signed(file)
    },
    "the disk image holds the app" = function() {
      image <- dist_file(project, ".dmg")
      run_tool("hdiutil", c("verify", image))
      place <- file.path(root, "image")
      dir.create(place)
      run_tool("hdiutil", c("attach", "-nobrowse", "-readonly", "-mountpoint",
                            place, image))
      on.exit(run_tool("hdiutil", c("detach", place)), add = TRUE)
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
      must_equal(field("Package"), TEST_SLUG, "Package")
      must_equal(field("Version"), VERSION, "Version")
      must_equal(field("Architecture"), "amd64", "Architecture")
      stop_unless(startsWith(field("Maintainer"), TEST_PUBLISHER),
                  paste("Maintainer is", field("Maintainer")))
      needs <- strsplit(field("Depends"), ", *")[[1]]
      stop_unless(all(c("libwebkit2gtk-4.1-0", "libgtk-3-0") %in% sub(" .*$", "", needs)),
                  paste("Depends is", field("Depends")))
      # The path is the sixth column and may hold spaces.
      listed <- tool_lines("dpkg-deb", c("--contents", deb))
      must_list(sub("^([^ ]+ +){5}([.]?/)?", "/", listed), c(
        file.path("/usr/bin", TEST_SLUG),
        file.path("/usr/lib", TEST_NAME, "resources", "shinytauri.json")
      ))
    },
    "the deb installs, starts and goes away" = starts("deb", function(copy) {
      shown <- run_tool("dpkg-query", c("--show", "--showformat",
                                        "${Version} ${db:Status-Status}", TEST_SLUG))
      must_equal(shown, paste(VERSION, "installed"), "The package")
    }),
    "the rpm says what it installs, and is signed" = function() {
      rpm <- dist_file(project, ".rpm")
      signed(rpm)
      field <- function(name) {
        run_tool("rpm", c("--query", "--package", "--queryformat",
                          paste0("%{", name, "}"), rpm))
      }
      must_equal(field("NAME"), TEST_SLUG, "Name")
      must_equal(field("VERSION"), VERSION, "Version")
      must_equal(field("RELEASE"), "1", "Release")
      must_equal(field("ARCH"), "x86_64", "Architecture")
      must_equal(field("URL"), "https://example.org/", "URL")
      # Tauri gets no licence for an rpm: the setting is for Windows.
      note("the rpm's License is '", field("LICENSE"), "'")
      needs <- tool_lines("rpm", c("--query", "--package", "--requires", rpm))
      stop_unless(any(grepl("webkit2gtk", needs)) && any(grepl("gtk3|libgtk-3", needs)),
                  paste("The rpm requires", paste(needs, collapse = ", ")))
      must_list(tool_lines("rpm", c("--query", "--package", "--list", rpm)), c(
        file.path("/usr/bin", TEST_SLUG),
        file.path("/usr/lib", TEST_NAME, "resources", "shinytauri.json")
      ))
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
    "the setup is signed, installs, starts and goes away" = function() {
      signed(dist_file(project, "-setup.exe"))
      starts("nsis", function(copy) {
        signed(copy$program)
        must_equal(windows_info("program", copy$program)$version, VERSION,
                   "The program's version")
        expect_installed(copy, "HKCU:\\Software")
      })()
      expect_gone()
    },
    "the msi says what it installs" = function() {
      msi <- dist_file(project, ".msi")
      signed(msi)
      shown <- windows_info("msi", normalizePath(msi))
      found <- shown$properties
      must_equal(found$ProductName, TEST_NAME, "ProductName")
      must_equal(found$ProductVersion, VERSION, "ProductVersion")
      must_equal(found$Manufacturer, TEST_PUBLISHER, "Manufacturer")
      must_equal(toupper(gsub("[{}]", "", found$UpgradeCode)),
                 toupper(uuid_v5(IDENTIFIER)), "UpgradeCode")
      stop_unless(grepl(license_rtf(TEST_LICENSE), shown$license, fixed = TRUE),
                  paste("The license is", shown$license))
    },
    "the msi installs, starts and goes away" = function() {
      starts("msi", function(copy) {
        signed(copy$program)
        expect_installed(copy, "HKLM:\\Software")
      })()
      expect_gone()
    }
  )
)

# The app's one entry in the list of installed apps, under `place`.
expect_installed <- function(copy, place) {
  apps <- windows_info("installed", TEST_NAME)$apps
  stop_unless(is.data.frame(apps) && nrow(apps) == 1L,
              "The app is not in the list of installed apps once")
  must_equal(apps$place, place, "The entry's place")
  must_equal(apps$version, VERSION, "The entry's version")
  must_equal(apps$publisher, TEST_PUBLISHER, "The entry's publisher")
  must_equal(tolower(apps$folder), tolower(copy$path), "The entry's folder")
}
expect_gone <- function() {
  stop_unless(length(windows_info("installed", TEST_NAME)$apps) == 0L,
              "The app is still in the list of installed apps")
}

passed <- without_webkit_folders(os, function() {
  mapply(check, names(checks), checks)
})
unlink(root, recursive = TRUE)
quit(status = if (all(passed)) 0L else 1L)
