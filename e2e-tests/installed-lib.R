# Helpers for update.R and installers.R: build the test app, sign it with a
# certificate or key made for the run, install it, and follow the installed
# copy through its log. smoke-lib.R must be sourced first.
#
# An installed copy ignores the variables that the bare binary reads, so its
# home is HOME, or on Windows the real one, and its log file tells how it is.

TEST_NAME <- "Shinytauri Test App"
TEST_SLUG <- "shinytauri-test-app"
TEST_PUBLISHER <- "Shinytauri Tests"
TEST_LICENSE <- "License of the test app: {braces}, a \\ and \u00fc."
TEST_PASSWORD <- "for this test only"
INSTALL_LIMIT <- 300        # s for an installer, whatever --timeout is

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
  tryCatch(after(problem), error = function(e) note("after it: ", conditionMessage(e)))
  if (is.null(problem)) {
    report(paste("SMOKE PASS", label))
  } else {
    report(sprintf("SMOKE FAIL %s: %s", label, problem))
  }
  is.null(problem)
}

# Runs `f` on each of `items`, and stops with every problem at once.
try_each <- function(items, f) {
  problems <- unlist(lapply(items, function(item) {
    tryCatch({
      f(item)
      NULL
    }, error = conditionMessage)
  }))
  stop_unless(length(problems) == 0L, paste(problems, collapse = "\n    "))
}

# Runs every function, and stops with every problem at once.
all_of <- function(...) try_each(list(...), function(step) step())

# Stops with every entry of the named list `wanted` that `found` has not.
must_match <- function(found, wanted) {
  try_each(names(wanted), function(name) {
    stop_unless(identical(found[[name]], wanted[[name]]), sprintf(
      "%s is '%s', not '%s'", name, paste(found[[name]], collapse = ", "),
      paste(wanted[[name]], collapse = ", ")
    ))
  })
}

# Runs each of the functions `attempts`, a check of its own by its name, until
# one passes. Returns whether each one `passed`, and the `value` of the last.
# So a build that fails with a signature still gives an app to test.
first_that_works <- function(attempts) {
  result <- new.env()
  passed <- logical()
  for (label in names(attempts)) {
    passed <- c(passed, check(label, function() {
      result$value <- attempts[[label]]()
    }))
    if (utils::tail(passed, 1)) break
  }
  list(passed = passed, value = result$value)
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
  ), env = env, limit = 180)
  jsonlite::fromJSON(out, simplifyVector = TRUE)
}

# ---- Build ------------------------------------------------------------------

# Every installer that the system can build.
test_formats <- function(os) {
  switch(os, linux = c("deb", "rpm"), win = "msi")
}

# Builds the app in `source`, r-min unless named, as `version` into `dest`
# with export(). `updates` holds arguments for enable_auto_updates(), `env`
# the variables that sign, and `formats` the installers beyond the system's
# own. Returns the project's folder.
build_test_app <- function(dest, version, os, strategy, updates = NULL,
                           sign = FALSE, env = character(),
                           formats = test_formats(os),
                           source = file.path("e2e-tests", "r-min")) {
  app <- paste0(dest, "-source")
  # A build that failed can have left both.
  unlink(c(app, dest), recursive = TRUE)
  dir.create(app, recursive = TRUE)
  file.copy(list.files(source, full.names = TRUE), app, recursive = TRUE)
  writeLines(enc2utf8(TEST_LICENSE), file.path(app, "LICENSE.txt"), useBytes = TRUE)
  config <- list(
    app = list(name = TEST_NAME, slug = TEST_SLUG, version = version,
               description = "A small app for tests",
               author = list(name = TEST_PUBLISHER, email = "tests@example.org"),
               homepage = "https://example.org/"),
    installer = list(license_file = "LICENSE.txt"),
    signing = list(linux = list(gpg_sign = sign && os == "linux"))
  )
  if (length(formats) > 0L) config$build <- list(formats = as.list(formats))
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

# Where the app is once `installer` has installed it: `path` is what is
# installed and `program` what starts it. On macOS and for an AppImage that is
# in the folder `place`, which also holds a home of its own. `projects` are the
# builds that can be installed there, the first one first. `out` is the folder
# for the app's output and the installers' logs, and `limit` the limit in
# seconds for each wait.
app_copy <- function(projects, installer, place, out, os, limit) {
  copy <- list(os = os, installer = installer, projects = projects, place = place,
               out = out, output = file.path(out, paste0(installer, ".out")),
               limit = limit, home = file.path(place, "home"))
  if (os == "win") {
    copy$home <- Sys.getenv("USERPROFILE")
    folder <- Sys.getenv(if (installer == "nsis") "LOCALAPPDATA" else "ProgramFiles")
    copy$path <- file.path(normalizePath(folder), TEST_NAME, fsep = "\\")
    copy$program <- file.path(copy$path, paste0(TEST_SLUG, ".exe"), fsep = "\\")
  } else if (installer == "app") {
    copy$path <- file.path(place, paste0(TEST_NAME, ".app"))
    copy$program <- file.path(copy$path, "Contents", "MacOS", TEST_SLUG)
  } else if (installer == "appimage") {
    copy$path <- copy$program <- file.path(place, paste0(TEST_SLUG, ".AppImage"))
  } else {
    copy$path <- copy$program <- file.path("/usr/bin", TEST_SLUG)
  }
  copy
}

# Runs an installer and says how it ended. `accept` are the exit codes that
# are fine, and `log` a file that the installer writes.
run_installer <- function(command, args, accept = 0L, log = NULL, ...) {
  # Through a file, as msiexec writes UTF-16, which processx cannot read.
  output <- tempfile("installer-")
  on.exit(unlink(output), add = TRUE)
  ran <- processx::run(command, args, error_on_status = FALSE, stdout = output,
                       stderr = "2>&1", timeout = INSTALL_LIMIT, ...)
  said <- sprintf("%s %s ended with status %s%s", basename(command),
                  paste(args, collapse = " "), ran$status,
                  if (isTRUE(ran$timeout)) ", stopped at its limit" else "")
  note(said)
  if (!is.null(log)) said <- c(said, log_extract(read_log(log)))
  stop_unless(ran$status %in% accept, paste(
    c(said, read_log(output)),
    collapse = "\n    "
  ))
  invisible(ran$status)
}

# Runs msiexec with a log in `out`. It ends with 1618 while another
# installation is going on, such as that of an update.
run_msi <- function(action, msi, out, accept = 0L) {
  log <- file.path(out, sprintf("msiexec%s-%s.log", sub("/", "-", action),
                                format(Sys.time(), "%H%M%S")))
  end <- Sys.time() + INSTALL_LIMIT
  repeat {
    status <- run_installer(
      "msiexec", c(action, normalizePath(msi), "/qn", "/norestart", "/l*v",
                   normalizePath(log, mustWork = FALSE)),
      accept = c(accept, 1618L), log = log
    )
    if (status != 1618L) return(invisible(status))
    stop_unless(Sys.time() < end, "Another installation did not end")
    Sys.sleep(5)
  }
}

# The lines of a log file. Windows Installer writes UTF-16.
read_log <- function(file) {
  if (!file.exists(file)) return(paste("There is no", file))
  bytes <- readBin(file, "raw", file.size(file))
  text <- if (length(bytes) > 1L && all(bytes[1:2] == as.raw(c(0xff, 0xfe)))) {
    iconv(list(bytes[-(1:2)]), "UTF-16LE", "UTF-8", sub = "?")
  } else {
    iconv(rawToChar(bytes[bytes != as.raw(0)]), "UTF-8", "UTF-8", sub = "?")
  }
  strsplit(text, "\r?\n")[[1]]
}

# What matters of an installer's long log: the lines about a failure or the
# folder, each with the two before it, and the end.
log_extract <- function(lines, last = 15L) {
  hits <- grep("return value 3|error|INSTALLDIR|another version", lines, ignore.case = TRUE)
  keep <- c(outer(0:2, hits, function(before, at) at - before),
            seq_along(lines)[seq_along(lines) > length(lines) - last])
  keep <- sort(unique(keep[keep > 0L]))
  utils::tail(lines[keep], 80L)
}

install_app <- function(copy) {
  project <- copy$projects[[1]]
  dir.create(copy$place, recursive = TRUE, showWarnings = FALSE)
  switch(copy$installer,
    app = run_tool("ditto", c(dist_file(project, paste0(TEST_NAME, ".app")), copy$path)),
    appimage = {
      file.copy(dist_file(project, ".AppImage"), copy$path, overwrite = TRUE)
      Sys.chmod(copy$path, "0755")
    },
    deb = run_installer("sudo", c("apt-get", "install", "-y",
                                  normalizePath(dist_file(project, ".deb")))),
    # The setup looks for its options in the whole command line, where a
    # folder after a slash could look like one.
    nsis = run_installer(normalizePath(dist_file(project, "-setup.exe")), "/S"),
    msi = run_msi("/i", dist_file(project, ".msi"), copy$out, accept = c(0L, 3010L))
  )
  stop_unless(file.exists(copy$program), paste("The installer did not write", copy$program))
}

# Removes an installed copy with the system's own way, and stops when
# anything is left.
remove_app <- function(copy) {
  if (copy$installer == "deb") {
    run_installer("sudo", c("apt-get", "remove", "-y", TEST_SLUG))
  } else if (copy$installer == "nsis" && dir.exists(copy$path)) {
    # `_?=` keeps the uninstaller from going on as a copy of itself after it
    # has ended. Its file stays then, and the option must be the last one.
    # Without /DELETEAPPDATA the registry keeps the folder, and an msi would
    # install there.
    run_installer(file.path(copy$path, "uninstall.exe", fsep = "\\"),
                  c("/S", "/DELETEAPPDATA", paste0("_?=", copy$path)),
                  windows_verbatim_args = TRUE)
    left <- setdiff(list.files(copy$path, recursive = TRUE), "uninstall.exe")
    stop_unless(length(left) == 0L,
                paste("The uninstaller left", paste(left, collapse = ", ")))
    unlink(copy$path, recursive = TRUE)
  } else if (copy$installer == "msi") {
    # 1605 says that this version is not the one that is installed.
    for (project in copy$projects) {
      run_msi("/x", dist_file(project, ".msi"), copy$out, accept = c(0L, 1605L, 3010L))
    }
  }
  if (copy$os == "win") {
    found <- windows_info("installed", TEST_NAME, TEST_PUBLISHER)
    stop_unless(length(found$apps) == 0L, "The app is still in the list of installed apps")
    stop_unless(is.null(found$remembered),
                paste("The registry still has the folder", found$remembered))
  }
  if (!copy$installer %in% c("app", "appimage")) {
    stop_unless(!file.exists(copy$program), paste("Still there:", copy$program))
  }
  unlink(copy$place, recursive = TRUE)
}

# Removes what is there of a copy in any way that works, so that a check that
# failed does not spoil the next ones.
clear_app <- function(copy) {
  try_quietly <- function(expr) {
    tryCatch(expr, error = function(e) note("while clearing up: ", conditionMessage(e)))
  }
  try_quietly(end_app(copy))
  if (copy$os == "win") try_quietly(windows_info("end-updates"))
  try_quietly(remove_app(copy))
  if (copy$os == "win") {
    try_quietly(windows_info("forget", TEST_NAME, TEST_PUBLISHER))
    unlink(copy$path, recursive = TRUE)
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

# How many lines the app's log and its output have now. The functions below
# look only at what comes after such a mark.
mark_app <- function(copy) {
  list(log = length(app_log(copy$home)), output = length(app_output(copy)))
}

# The lines that the app has printed after `mark`.
app_output <- function(copy, mark = list(output = 0L)) {
  if (!file.exists(copy$output)) return(character())
  lines <- read_log(copy$output)
  lines[seq_along(lines) > mark$output]
}

# Starts an installed copy, whose output is added to its file. Returns the
# mark from before the start, with the process. With `libraries`, the app's R
# finds shiny where this R does, so it installs nothing. An app with its own
# R has its own library, and must use it: R_LIBS, R_LIBS_USER and
# R_LIBS_SITE, where R would find this R's packages, name an empty folder.
start_app <- function(copy, env = character(), libraries = TRUE) {
  mark <- mark_app(copy)
  dir.create(copy$home, showWarnings = FALSE, recursive = TRUE)
  libraries <- if (libraries) {
    c(R_LIBS = paste(.libPaths(), collapse = .Platform$path.sep))
  } else {
    empty <- file.path(tempdir(), "no-r-library")
    dir.create(empty, showWarnings = FALSE)
    c(R_LIBS = empty, R_LIBS_USER = empty, R_LIBS_SITE = empty)
  }
  env <- c("current", SHINYTAURI_DEBUG = "1", libraries,
           if (copy$os != "win") c(HOME = copy$home),
           if (copy$os == "linux") c(APPIMAGE_EXTRACT_AND_RUN = "1"), env)
  mark$process <- processx::process$new(
    copy$program, env = env, stdout = paste0(">>", copy$output),
    stderr = "2>&1", cleanup = FALSE
  )
  mark
}

# Runs `body` on the copy. When it fails, prints what is needed to understand
# why, and passes the error on.
explained <- function(copy, body) {
  mark <- mark_app(copy)
  since <- Sys.time()
  tryCatch(body(copy), error = function(e) {
    note("failed: ", conditionMessage(e))
    show_log(copy, mark)
    show_state(copy, mark, since)
    stop(e)
  })
}

# Waits for a log line after `mark` whose text matches `pattern`.
wait_line <- function(copy, mark, pattern, alive = function() TRUE) {
  wait_for(sprintf("The log line '%s'", pattern), function() {
    hits <- grep(pattern, log_text(app_log(copy$home, mark$log)), value = TRUE)
    if (length(hits) > 0L) return(hits[[1]])
    alive()
    NULL
  }, copy$limit)
}

# Starts the copy and waits until it works as `version`: its server is ready,
# and then the window has loaded the app's page. The server answers without
# the window, so the first alone would pass for an app that shows nothing.
# `libraries` is start_app()'s.
start_as <- function(copy, version, env = character(), libraries = TRUE) {
  mark <- start_app(copy, env, libraries)
  alive <- function() {
    stop_unless(mark$process$is_alive(), paste(
      "The app ended with status", mark$process$get_exit_status()))
  }
  wait_line(copy, mark, paste0("^Version: ", gsub(".", "\\.", version, fixed = TRUE), "$"),
            alive)
  wait_line(copy, mark, "^Server ready on port ", alive)
  wait_for("The app's page in the window", function() {
    page <- smoke_app_page(app_output(copy, mark))
    if (is.null(page)) alive()
    page
  }, copy$limit)
  mark
}

# The app's page that the window loaded in the last of `starts` starts, from
# the app's output, or NULL.
last_page <- function(lines, starts) {
  at <- which(debug_hits(lines, "mark main_start "))
  if (length(at) < starts) return(NULL)
  smoke_app_page(lines[seq_along(lines) > at[[length(at)]]])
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

# ---- Explain a failure ------------------------------------------------------

# Prints lines under a title, or that there are none. What goes wrong here is
# printed too, so it never hides the failure.
show_lines <- function(title, lines) {
  lines <- tryCatch(lines, error = function(e) paste("not known:", conditionMessage(e)))
  if (length(lines) == 0L) lines <- "(nothing)"
  long <- nchar(lines) > 500L
  lines[long] <- paste0(substr(lines[long], 1L, 500L), "...")
  note(title, ":\n", paste0("    ", lines, collapse = "\n"))
}

show_log <- function(copy, mark) show_lines("the app's log", app_log(copy$home, mark$log))

# The windows that are open, from outside the app. macOS shows them only with a
# permission, so press-button.m lists them from inside.
open_windows <- function(os) {
  if (os == "mac") return("see the lines of [press-button] in the output, if any")
  xdotool <- smoke_xdotool(processx::run, 10)
  found <- xdotool("search", "--onlyvisible", "--name", ".")
  ids <- grep("^[0-9]+$", strsplit(found$stdout, "\n")[[1]], value = TRUE)
  vapply(ids, function(id) paste(id, trimws(xdotool("getwindowname", id)$stdout)), "")
}

# Prints what is needed to understand a check that failed, besides the app's
# log: its output, the windows that are open, what runs, and what the
# installers did since `since`.
show_state <- function(copy, mark, since) {
  show_lines("the app's output", app_output(copy, mark))
  if (copy$os != "win") {
    show_lines("the open windows", open_windows(copy$os))
    show_lines("the running processes", grep("shinytauri|msiexec", value = TRUE,
                                             smoke_processes(FALSE)))
    return(invisible())
  }
  state <- tryCatch(windows_info("state", TEST_NAME, TEST_PUBLISHER), error = identity)
  if (inherits(state, "error")) return(show_lines("the state of Windows", stop(state)))
  for (what in names(state)) show_lines(what, as.character(unlist(state[[what]])))
  # An msi that the app started writes a log when the system's policy says so.
  logs <- list.files(Sys.getenv("TEMP"), "^MSI.*[.]LOG$", full.names = TRUE,
                     ignore.case = TRUE)
  for (log in logs[file.mtime(logs) >= since]) {
    file.copy(log, copy$out, overwrite = TRUE)
    show_lines(paste("the log", basename(log)), log_extract(read_log(log)))
  }
}
