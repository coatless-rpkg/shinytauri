# Helpers for update.R and installers.R: build the test app, sign it with a
# certificate or key made for the run, install it, and follow the installed
# copy through its log. smoke-lib.R must be sourced first.
#
# An installed copy ignores the variables that the bare binary reads, so its
# home is HOME, or on Windows the real one, and its log file tells how it is.

TEST_NAME <- "Shinytauri Test App"
TEST_SLUG <- "shinytauri-test-app"
TEST_PUBLISHER <- "Shinytauri Tests"
TEST_LICENSE <- "Licence of the test app: {braces}, a \\ and \u00fc."
TEST_PASSWORD <- "for this test only"

# Reads the options `--<name> <value>` over the defaults in `opts`. A default
# that is TRUE or FALSE belongs to a flag without a value.
script_args <- function(args, opts) {
  while (length(args) > 0L) {
    name <- sub("^--", "", args[[1]])
    if (!startsWith(args[[1]], "--") || !name %in% names(opts)) {
      stop("Unknown option: ", args[[1]], call. = FALSE)
    }
    if (is.logical(opts[[name]])) {
      opts[[name]] <- TRUE
      args <- args[-1]
      next
    }
    if (length(args) < 2L) stop(args[[1]], " needs a value", call. = FALSE)
    opts[[name]] <- args[[2]]
    args <- args[-(1:2)]
  }
  opts$timeout <- suppressWarnings(as.numeric(opts$timeout))
  if (is.na(opts$timeout) || opts$timeout <= 0) {
    stop("--timeout must be a number of seconds", call. = FALSE)
  }
  opts
}

# Writes a verdict to the output and, on GitHub, to the job's summary.
report <- function(line) {
  cat(line, "\n", sep = "")
  summary <- Sys.getenv("GITHUB_STEP_SUMMARY")
  if (nzchar(summary)) cat(line, "\n", sep = "", file = summary, append = TRUE)
}

note <- function(...) cat("SMOKE ", ..., "\n", sep = "")

stop_unless <- function(ok, what) if (!isTRUE(ok)) stop(what, call. = FALSE)

# Runs `body` and returns whether it passed, after `SMOKE PASS <label>` or
# `SMOKE FAIL <label>: <reason>`. `after` runs in between.
check <- function(label, body, after = function(problem) NULL) {
  problem <- tryCatch({
    body()
    NULL
  }, error = conditionMessage)
  after(problem)
  if (is.null(problem)) {
    report(paste("SMOKE PASS", label))
  } else {
    report(sprintf("SMOKE FAIL %s: %s", label, problem))
  }
  is.null(problem)
}

# The first result of `test` that is not empty or FALSE, tried twice a second.
wait_for <- function(what, test, limit) {
  end <- Sys.time() + limit
  repeat {
    result <- test()
    if (length(result) > 0L && !isFALSE(result)) return(result)
    if (Sys.time() > end) {
      stop(sprintf("%s not within %g s", what, limit), call. = FALSE)
    }
    Sys.sleep(0.5)
  }
}

# Runs a program and returns its output, or stops with it when it fails.
# `merge` adds the errors to the output, where some tools write everything.
run_tool <- function(command, args = character(), env = NULL, limit = 600,
                     merge = FALSE) {
  ran <- processx::run(command, args, env = env, error_on_status = FALSE,
                       timeout = limit)
  stop_unless(identical(ran$status, 0L), sprintf(
    "%s ended with status %s: %s", basename(command), ran$status,
    trimws(paste(ran$stdout, ran$stderr))
  ))
  if (merge) paste0(ran$stdout, ran$stderr) else ran$stdout
}

tool_lines <- function(...) strsplit(run_tool(...), "\r?\n")[[1]]

# What windows.ps1 answers to `action`.
windows_info <- function(action, ..., env = NULL) {
  out <- run_tool("powershell.exe", c(
    "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File",
    normalizePath(file.path("e2e-tests", "windows.ps1")), action, ...
  ), env = env)
  jsonlite::fromJSON(out, simplifyVector = TRUE)
}

# ---- Build ------------------------------------------------------------------

# Every installer that the system can build.
test_formats <- function(os) {
  switch(os, linux = c("deb", "rpm"), win = "msi")
}

# Builds r-min as `version` into `dest` with export(). `updates` holds
# arguments for enable_auto_updates(), and `env` the variables that sign.
# Returns the project's folder.
build_test_app <- function(dest, version, os, strategy, updates = NULL,
                           sign = FALSE, env = character()) {
  app <- paste0(dest, "-source")
  dir.create(app, recursive = TRUE)
  file.copy(file.path("e2e-tests", "r-min", "app.R"), app)
  writeLines(enc2utf8(TEST_LICENSE), file.path(app, "LICENSE.txt"), useBytes = TRUE)
  config <- list(
    app = list(name = TEST_NAME, slug = TEST_SLUG, version = version,
               description = "A small app for tests",
               author = list(name = TEST_PUBLISHER, email = "tests@example.org"),
               homepage = "https://example.org/"),
    installer = list(license_file = "LICENSE.txt"),
    signing = list(linux = list(gpg_sign = sign && os == "linux"))
  )
  if (!is.null(test_formats(os))) {
    config$build <- list(formats = as.list(test_formats(os)))
  }
  yaml::write_yaml(config, file.path(app, "_shinytauri.yml"))
  if (!is.null(updates)) {
    do.call(enable_auto_updates, c(list(app, verbose = FALSE), updates))
  }
  started <- Sys.time()
  withr::with_envvar(env, {
    export(app, dest, runtime_strategy = strategy, sign = sign)
  })
  project <- file.path(dest, "tauri-app")
  note(sprintf("built %s in %.0f s: %s", version,
               as.numeric(Sys.time() - started, units = "secs"),
               paste(list.files(file.path(project, "dist")), collapse = ", ")))
  project
}

# The one file in the project's dist/ with this ending.
dist_file <- function(project, ending) {
  files <- list.files(file.path(project, "dist"), full.names = TRUE)
  files <- files[endsWith(files, ending)]
  stop_unless(length(files) == 1L, sprintf("dist/ has %d files that end in %s",
                                           length(files), ending))
  files
}

# The variables that sign the update files with the key in the file `key`.
update_key_env <- function(key) {
  c(TAURI_SIGNING_PRIVATE_KEY = readLines(key, warn = FALSE),
    TAURI_SIGNING_PRIVATE_KEY_PASSWORD = TEST_PASSWORD)
}

# ---- Sign -------------------------------------------------------------------

# Makes a certificate or key that only this run knows, in `dir`. Returns the
# variables for the build in `env`, and what is public: the signer's `id`,
# and on Linux the `public` key's file.
make_signer <- function(os, dir) {
  dir.create(dir, recursive = TRUE, mode = "0700")
  name <- "Shinytauri Test Signer"
  if (os == "win") {
    pfx <- file.path(normalizePath(dir), "signer.pfx")
    made <- windows_info("new-certificate", pfx, name,
                         env = c("current", PFX_PASSWORD = TEST_PASSWORD))
    return(list(id = made$thumbprint,
                env = c(WIN_CSC_LINK = pfx, WIN_CSC_KEY_PASSWORD = TEST_PASSWORD)))
  }
  if (os == "mac") {
    at <- function(file) file.path(dir, file)
    writeLines(c("[req]", "distinguished_name = dn", "x509_extensions = ext",
                 "prompt = no", "[dn]", paste("CN =", name), "[ext]",
                 "basicConstraints = critical,CA:false",
                 "keyUsage = critical,digitalSignature",
                 "extendedKeyUsage = critical,codeSigning"), at("signer.cnf"))
    run_tool("/usr/bin/openssl", c("req", "-x509", "-newkey", "rsa:2048", "-nodes",
                                   "-days", "2", "-config", at("signer.cnf"),
                                   "-keyout", at("signer.key"), "-out", at("signer.crt")))
    run_tool("/usr/bin/openssl", c("pkcs12", "-export", "-name", name,
                                   "-inkey", at("signer.key"), "-in", at("signer.crt"),
                                   "-out", at("signer.p12"), "-passout", "env:P12_PASSWORD"),
             env = c("current", P12_PASSWORD = TEST_PASSWORD))
    return(list(id = name, env = c(CSC_LINK = at("signer.p12"),
                                   CSC_KEY_PASSWORD = TEST_PASSWORD)))
  }
  gpg <- function(...) {
    run_tool("gpg", c("--batch", "--yes", "--pinentry-mode", "loopback",
                      "--passphrase", TEST_PASSWORD, ...),
             env = c("current", GNUPGHOME = dir))
  }
  # rpm reads RSA keys everywhere, and newer kinds only in newer versions.
  gpg("--quick-generate-key", paste(name, "<tests@example.org>"), "rsa3072", "sign", "2d")
  shown <- tool_lines("gpg", c("--batch", "--list-keys", "--with-colons"),
                      env = c("current", GNUPGHOME = dir))
  id <- strsplit(grep("^fpr:", shown, value = TRUE)[[1]], ":", fixed = TRUE)[[1]][[10]]
  public <- file.path(dir, "signer.pub")
  gpg("--armor", "--output", public, "--export", id)
  secret <- gpg("--armor", "--export-secret-keys", id)
  list(id = id, public = public, env = c(
    GNUPGHOME = dir, GPG_KEY = id, APPIMAGETOOL_SIGN_PASSPHRASE = TEST_PASSWORD,
    TAURI_SIGNING_RPM_KEY = secret, TAURI_SIGNING_RPM_KEY_PASSPHRASE = TEST_PASSWORD
  ))
}

# Keeps what is public of a signer in the folder `dir`, and reads it again.
write_signer <- function(signer, dir) {
  jsonlite::write_json(list(id = signer$id), file.path(dir, "signer.json"),
                       auto_unbox = TRUE)
  if (!is.null(signer$public)) {
    file.copy(signer$public, file.path(dir, "signer.pub"), overwrite = TRUE)
  }
}
read_signer <- function(dir) {
  file <- file.path(dir, "signer.json")
  if (!file.exists(file)) return(NULL)
  list(id = jsonlite::read_json(file)$id, public = file.path(dir, "signer.pub"))
}

# The bytes of an AppImage with those of the sections `names` as zeros, and
# the sections themselves. An AppImage holds its own signature, which is made
# of the file before it was put in.
appimage_sections <- function(bytes, headers, names) {
  found <- lapply(names, function(name) {
    row <- grep(paste0(" ", name, " "), headers, fixed = TRUE, value = TRUE)
    stop_unless(length(row) == 1L, paste("The AppImage has no section", name))
    # After the name: type, address, offset and size, in hexadecimal.
    fields <- strsplit(trimws(sub(paste0("^.*", gsub(".", "\\.", name, fixed = TRUE)),
                                  "", row)), " +")[[1]]
    strtoi(fields[3:4], 16L)
  })
  content <- list()
  for (i in seq_along(names)) {
    at <- found[[i]][[1]] + seq_len(found[[i]][[2]])
    content[[names[[i]]]] <- bytes[at]
    bytes[at] <- as.raw(0)
  }
  list(bytes = bytes, content = content)
}

# Stops unless the system's own tool finds the signer's signature on `file`.
# No system trusts a certificate made for a test, and that alone is accepted.
expect_signed <- function(file, signer, os, work = tempfile("signed-")) {
  if (os == "win") {
    found <- windows_info("signature", normalizePath(file))
    stop_unless(identical(found$thumbprint, signer$id), paste(
      basename(file), "is signed by", found$thumbprint %||% "nobody"))
    stop_unless(found$status %in% c("Valid", "UnknownError", "NotTrusted"),
                paste0("The signature of ", basename(file), ": ", found$status))
    stop_unless(nzchar(found$timestamp %||% ""),
                paste(basename(file), "has no timestamp"))
    return(invisible())
  }
  if (os == "mac") {
    run_tool("codesign", c("--verify", "--deep", "--strict", file))
    details <- tool_lines("codesign", c("-d", "-vv", file), merge = TRUE)
    stop_unless(paste0("Authority=", signer$id) %in% details,
                paste(basename(file), "is not signed by the test's certificate"))
    return(invisible())
  }
  dir.create(work, mode = "0700")
  on.exit(unlink(work, recursive = TRUE), add = TRUE)
  if (endsWith(file, ".rpm")) {
    # A key database of its own, so that the system's stays as it is.
    db <- c("--define", paste("_dbpath", file.path(work, "db")))
    run_tool("rpm", c(db, "--initdb"))
    run_tool("rpm", c(db, "--import", signer$public))
    shown <- run_tool("rpm", c(db, "--checksig", "--verbose", file))
    # rpm names the key by the end of its fingerprint.
    stop_unless(grepl(tolower(substring(signer$id, 33)), tolower(shown), fixed = TRUE),
                paste("rpm found another signer:", shown))
    return(invisible())
  }
  headers <- tool_lines("readelf", c("--section-headers", "--wide", file))
  parts <- appimage_sections(readBin(file, "raw", file.size(file)), headers,
                             c(".sha256_sig", ".sig_key"))
  image <- file.path(work, "image")
  writeBin(parts$bytes, image)
  # The signature is text, and zeros fill the rest of its section.
  signature <- file.path(work, "image.sig")
  content <- parts$content[[".sha256_sig"]]
  stop_unless(any(content != as.raw(0)), "The AppImage is not signed")
  writeBin(content[content != as.raw(0)], signature)
  digest <- file.path(work, "digest")
  cat(sub(" .*$", "", run_tool("sha256sum", image)), file = digest, sep = "")
  keyring <- file.path(work, "keyring")
  run_tool("gpg", c("--batch", "--homedir", work, "--output", keyring,
                    "--dearmor", signer$public))
  shown <- run_tool("gpgv", c("--keyring", keyring, "--status-fd", "1",
                              signature, digest))
  stop_unless(grepl(paste("VALIDSIG", signer$id), shown, fixed = TRUE),
              paste("gpg found another signer:", shown))
}

# ---- Install ----------------------------------------------------------------

# Installs the project's app from `installer` into the folder `place`, or on
# Windows and for a deb where that installer puts it. Returns the installed
# copy: `path` is what was installed and `program` what starts it. `place`
# holds a home of its own, and `limit` is the limit in seconds for each wait.
install_app <- function(project, installer, place, os, limit) {
  dir.create(place, recursive = TRUE)
  copy <- list(os = os, installer = installer, project = project, place = place,
               limit = limit, home = file.path(place, "home"))
  if (installer == "app") {
    copy$path <- file.path(place, paste0(TEST_NAME, ".app"))
    run_tool("ditto", c(file.path(project, "dist", paste0(TEST_NAME, ".app")), copy$path))
    copy$program <- file.path(copy$path, "Contents", "MacOS", TEST_SLUG)
  } else if (installer == "appimage") {
    copy$path <- copy$program <- file.path(place, paste0(TEST_SLUG, ".AppImage"))
    file.copy(dist_file(project, ".AppImage"), copy$path)
    Sys.chmod(copy$path, "0755")
  } else if (installer == "deb") {
    run_tool("sudo", c("apt-get", "install", "-y",
                       normalizePath(dist_file(project, ".deb"))))
    copy$path <- copy$program <- file.path("/usr/bin", TEST_SLUG)
  } else {
    copy$home <- Sys.getenv("USERPROFILE")
    if (installer == "nsis") {
      folder <- Sys.getenv("LOCALAPPDATA")
      run_tool(dist_file(project, "-setup.exe"), "/S", limit = limit)
    } else {
      folder <- Sys.getenv("ProgramFiles")
      run_tool("msiexec", c("/i", normalizePath(dist_file(project, ".msi")),
                            "/qn", "/norestart"), limit = limit)
    }
    copy$path <- file.path(normalizePath(folder), TEST_NAME, fsep = "\\")
    copy$program <- file.path(copy$path, paste0(TEST_SLUG, ".exe"), fsep = "\\")
  }
  stop_unless(file.exists(copy$program), paste("Not installed:", copy$program))
  copy
}

# Removes an installed copy with the system's own way. `project` is the one
# whose version is installed now.
remove_app <- function(copy, project = copy$project) {
  if (copy$installer == "deb") {
    run_tool("sudo", c("apt-get", "remove", "-y", TEST_SLUG))
  } else if (copy$installer == "nsis" && dir.exists(copy$path)) {
    # `_?=` keeps the uninstaller from going on as a copy of itself after it
    # has ended. Its file stays then, and the option must be the last one.
    # Without /DELETEAPPDATA the registry keeps the folder, and an msi would
    # install there.
    ran <- processx::run(file.path(copy$path, "uninstall.exe", fsep = "\\"),
                         c("/S", "/DELETEAPPDATA", paste0("_?=", copy$path)),
                         windows_verbatim_args = TRUE, error_on_status = FALSE,
                         timeout = copy$limit)
    stop_unless(identical(ran$status, 0L), "The uninstaller failed")
    stop_unless(all(list.files(copy$path) == "uninstall.exe"),
                "The uninstaller left files")
    unlink(copy$path, recursive = TRUE)
  } else if (copy$installer == "msi" && dir.exists(copy$path)) {
    run_tool("msiexec", c("/x", normalizePath(dist_file(project, ".msi")),
                          "/qn", "/norestart"), limit = copy$limit)
  }
  if (!copy$installer %in% c("app", "appimage")) {
    stop_unless(!file.exists(copy$program), paste("Still there:", copy$program))
  }
  unlink(copy$place, recursive = TRUE)
}

# ---- Run --------------------------------------------------------------------

# The lines of the app's log files under `home`, oldest first, without those
# before line `from`. Only a line that has ended counts.
app_log <- function(home, from = 0L) {
  files <- smoke_log_files(home)
  files <- files[basename(dirname(dirname(files))) == TEST_SLUG]
  lines <- lapply(files, function(file) {
    text <- rawToChar(readBin(file, "raw", file.size(file)))
    Encoding(text) <- "UTF-8"
    lines <- strsplit(text, "\r?\n")[[1]]
    if (endsWith(text, "\n")) lines else utils::head(lines, -1)
  })
  lines <- as.character(unlist(lines))
  lines[seq_along(lines) > from]
}

# The text of log lines, without their time and level.
log_text <- function(lines) sub("^\\[[^]]*\\] \\[[A-Z]+\\] ", "", lines)

# The version that each start in `lines` logged.
log_versions <- function(lines) {
  sub("^Version: ", "", grep("^Version: ", log_text(lines), value = TRUE))
}

# The ids of the processes, among the lines of `ps -Ao pid=,args=`, that run
# the program at `path`.
program_pids <- function(lines, path) {
  program <- sub("^ *[0-9]+ +", "", lines)
  as.integer(sub("^ *([0-9]+).*$", "\\1", lines[startsWith(program, path)]))
}

app_pids <- function(copy) {
  if (copy$os == "win") {
    return(as.integer(windows_info("running", copy$program)$ids))
  }
  program_pids(smoke_processes(FALSE), copy$program)
}

# Starts an installed copy, whose output is added to the file `output`.
# Returns how many lines its log had before.
start_app <- function(copy, output, env = character()) {
  from <- length(app_log(copy$home))
  dir.create(copy$home, showWarnings = FALSE)
  # The app's R finds shiny where this R does, so it installs nothing.
  libraries <- paste(.libPaths(), collapse = .Platform$path.sep)
  env <- c("current", SHINYTAURI_DEBUG = "1", R_LIBS = libraries,
           if (copy$os != "win") c(HOME = copy$home),
           if (copy$os == "linux") c(APPIMAGE_EXTRACT_AND_RUN = "1"), env)
  cat("\n", file = output, append = TRUE)
  processx::process$new(copy$program, env = env, stdout = paste0(">>", output),
                        stderr = "2>&1", cleanup = FALSE)
  from
}

# Waits for a log line after line `from` whose text matches `pattern`.
wait_line <- function(copy, from, pattern) {
  wait_for(sprintf("The log line '%s'", pattern), function() {
    hits <- grep(pattern, log_text(app_log(copy$home, from)), value = TRUE)
    if (length(hits) > 0L) hits[[1]]
  }, copy$limit)
}

# Starts the copy and waits until it works as `version`.
start_as <- function(copy, output, version, env = character()) {
  from <- start_app(copy, output, env)
  wait_line(copy, from, paste0("^Version: ", gsub(".", "\\.", version, fixed = TRUE), "$"))
  wait_line(copy, from, "^Server ready on port ")
  from
}

wait_end <- function(copy) {
  wait_for("The app's end", function() length(app_pids(copy)) == 0L, copy$limit)
}

# Ends this copy's own processes without its Quit, which installs no update.
end_app <- function(copy) {
  pids <- app_pids(copy)
  if (copy$installer == "appimage") {
    # The AppImage's own process passes no signal on to the app in it.
    inner <- lapply(pids, function(pid) ps::ps_children(ps::ps_handle(pid), TRUE))
    pids <- c(pids, vapply(unlist(inner, recursive = FALSE), ps::ps_pid, 1L))
  }
  for (pid in pids) {
    if (copy$os == "win") {
      processx::run("taskkill", c("/F", "/T", "/PID", pid), error_on_status = FALSE)
    } else {
      tools::pskill(pid, tools::SIGTERM)
    }
  }
  wait_end(copy)
}

# Runs `body` with the folders that WebKit keeps for the app on macOS removed
# afterwards. They are in the real home, whatever HOME is.
without_webkit_folders <- function(os, body) {
  kept <- function() {
    if (os != "mac") return(character())
    Sys.glob(file.path("~/Library", c("WebKit", "Caches", "HTTPStorages",
                                      "Saved Application State", "Preferences"),
                       paste0("com.shinytauri.", TEST_SLUG, "*")))
  }
  before <- kept()
  on.exit(unlink(setdiff(kept(), before), recursive = TRUE), add = TRUE)
  body()
}
