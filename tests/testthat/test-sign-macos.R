# The macOS signer, with stand-ins for security, codesign and xcrun.

mac_config <- function(...) list(signing = list(sign = TRUE, mac = list(...)))

local_mac <- function(identities = identity_listing(), ..., env = parent.frame()) {
  tools <- local_fake_apple_tools(identities, env = env)
  local_host("mac", "arm64", env = env)
  local_signing_env(..., env = env)
  tools
}

# --- The identity ---

test_that("the one Developer ID Application identity is found", {
  tools <- local_mac(identity_listing(
    c("Apple Development: Me (AAA)", FAKE_IDENTITY, "Developer ID Application: Old (BBB)"),
    c(strrep("B2", 20), FAKE_HASH, strrep("C3", 20)), trusted = c(TRUE, TRUE, FALSE)
  ))
  found <- find_signing_identities()
  expect_equal(nrow(found), 3)
  expect_equal(sum(found$valid), 2)

  signing <- resolve_signing(mac_config(), "mac")
  expect_equal(signing$identity, list(name = FAKE_IDENTITY, hash = FAKE_HASH))
  expect_length(signing$env, 0)
  # Looking changes nothing.
  expect_setequal(tools$log("security"), c("security [find-identity] [-p] [codesigning]",
                                           "security [list-keychains]"))
})

test_that("no identity, or several, stop", {
  local_mac(identity_listing(character(0), character(0), logical(0)))
  expect_error(resolve_signing(mac_config(), "mac"), class = "shinytauri_signing_no_identity")
  expect_error(resolve_signing(mac_config(identity = "Someone"), "mac"),
               class = "shinytauri_signing_no_identity")

  twice <- identity_listing(rep(FAKE_IDENTITY, 2), c(FAKE_HASH, strrep("C3", 20)))
  local_mac(twice)
  err <- expect_error(resolve_signing(mac_config(), "mac"),
                      class = "shinytauri_signing_no_identity")
  expect_match(conditionMessage(err), strrep("C3", 20), fixed = TRUE)
  # The hash says which one.
  expect_equal(resolve_signing(mac_config(identity = tolower(strrep("C3", 20))), "mac")$identity$hash,
               strrep("C3", 20))
})

test_that("an identity is wanted by name, by part of it, or by the variable", {
  local_mac(identity_listing(c("Alpha (A)", "Alpha Two (B)"), c(FAKE_HASH, strrep("C3", 20)),
                             trusted = c(FALSE, FALSE)))
  hash <- function(identity) resolve_signing(mac_config(identity = identity), "mac")$identity$hash
  expect_equal(hash("Alpha (A)"), FAKE_HASH)
  expect_equal(hash("Two"), strrep("C3", 20))
  expect_error(hash("Alpha"), class = "shinytauri_signing_no_identity")
  withr::local_envvar(APPLE_SIGNING_IDENTITY = "Two")
  expect_equal(hash("Alpha (A)"), strrep("C3", 20))
})

test_that("the ad-hoc identity does not count as signing", {
  local_mac()
  expect_error(resolve_signing(mac_config(identity = "-"), "mac"),
               class = "shinytauri_signing_no_identity")
})

test_that("a missing Apple tool stops", {
  local_mac()
  local_mocked_bindings(apple_tool = function(name) file.path("/no/such/place", name))
  expect_error(resolve_signing(mac_config(), "mac"), class = "shinytauri_signing_tool_missing")
})

# --- Notarization ---

test_that("an Apple ID is passed on under Tauri's names", {
  tools <- local_mac(APPLE_ID = "me@example.com", APPLE_APP_SPECIFIC_PASSWORD = "hunter2",
                     APPLE_PROVIDER_SHORT_NAME = "short")
  env <- resolve_signing(mac_config(team_id = "TEAM123456"), "mac")$env
  expect_equal(env, c(APPLE_ID = "me@example.com", APPLE_PASSWORD = "hunter2",
                      APPLE_TEAM_ID = "TEAM123456", APPLE_PROVIDER_SHORT_NAME = "short"))
  expect_equal(tools$log("xcrun"), c("xcrun [--find] [notarytool]", "xcrun [--find] [stapler]"))

  withr::local_envvar(APPLE_TEAM_ID = "OTHERTEAM1")
  expect_equal(resolve_signing(mac_config(team_id = "TEAM123456"), "mac")$env[["APPLE_TEAM_ID"]],
               "OTHERTEAM1")
  withr::local_envvar(APPLE_TEAM_ID = NA)
  expect_error(resolve_signing(mac_config(), "mac"),
               class = "shinytauri_signing_team_id_missing")

  tools$fail("xcrun --find", "unable to find utility")
  expect_error(resolve_signing(mac_config(team_id = "TEAM123456"), "mac"),
               class = "shinytauri_signing_tool_missing")
})

test_that("an API key works by shinyelectron's names and by Tauri's", {
  key <- withr::local_tempfile(fileext = ".p8")
  file.create(key)
  wanted <- function(env) {
    expect_equal(env[["APPLE_API_KEY"]], "KEYID")
    expect_equal(env[["APPLE_API_ISSUER"]], "issuer")
    expect_same_path(env[["APPLE_API_KEY_PATH"]], key)
    expect_length(env, 3)
  }
  local_signing_env(APPLE_API_KEY = key, APPLE_API_KEY_ID = "KEYID", APPLE_API_ISSUER = "issuer")
  wanted(notary_credentials(list()))
  local_signing_env(APPLE_API_KEY = "KEYID", APPLE_API_KEY_PATH = key, APPLE_API_ISSUER = "issuer")
  wanted(notary_credentials(list()))

  # Apple's tools look for the key in a few folders.
  home <- withr::local_tempdir()
  dir.create(file.path(home, "private_keys"))
  file.create(file.path(home, "private_keys", "AuthKey_KEYID.p8"))
  local_signing_env(APPLE_API_KEY = "KEYID", APPLE_API_ISSUER = "issuer")
  withr::with_envvar(c(HOME = home), {
    skip_if_not(path.expand("~") == home)
    expect_same_path(notary_credentials(list())[["APPLE_API_KEY_PATH"]],
                     file.path(home, "private_keys", "AuthKey_KEYID.p8"))
  })
})

test_that("credentials that cannot notarize the app warn and are left out", {
  expect_left_out <- function(class, ..., mac = list()) {
    local_signing_env(...)
    expect_warning(env <- notary_credentials(mac), class = class)
    expect_length(env, 0)
  }
  expect_left_out("shinytauri_signing_notarize_incomplete", APPLE_ID = "me@example.com")
  expect_left_out("shinytauri_signing_notarize_incomplete", APPLE_PASSWORD = "hunter2")
  expect_left_out("shinytauri_signing_notarize_incomplete", APPLE_API_KEY = "KEYID",
                  APPLE_API_KEY_PATH = "/no/such/key.p8", APPLE_API_ISSUER = "issuer")
  expect_left_out("shinytauri_signing_keychain_profile", APPLE_KEYCHAIN_PROFILE = "profile")
  expect_left_out("shinytauri_signing_notarize_skipped", mac = list(notarize = TRUE))

  local_signing_env()
  expect_silent(notary_credentials(list(notarize = FALSE)))
})

# --- The temporary keychain ---

test_that("a certificate goes into a temporary keychain that is removed again", {
  tools <- local_mac(identity_listing("Self-signed", trusted = FALSE),
                     CSC_LINK = fake_certificate(), CSC_KEY_PASSWORD = "hun\"ter\\2 $x")
  before <- tools$search()
  signing <- open_signing(resolve_signing(mac_config(), "mac"), verbose = FALSE)

  expect_equal(signing$identity$name, "Self-signed")
  expect_equal(signing$env[["APPLE_SIGNING_IDENTITY"]], FAKE_HASH)
  expect_equal(signing$conf$macOS$signingIdentity, "Self-signed")
  expect_equal(tools$search(), c(signing$keychain, before))
  expect_true(file.exists(signing$keychain))
  expect_equal(as.character(file.mode(signing$dir)), "700")
  expect_equal(as.character(file.mode(signing$certificate$path)), "600")

  # security reads the passwords from its input, not from its arguments.
  sent <- tools$stdin()
  expect_match(sent, "\"-P\" \"hun\\\"ter\\\\2 $x\"", fixed = TRUE, all = FALSE)
  password <- sub(".*\"-p\" \"([0-9a-f]{48})\".*", "\\1", sent[[1]])
  expect_equal(nchar(password), 48)
  expect_false(any(grepl(password, tools$log(), fixed = TRUE)))
  expect_false(any(grepl("hun", tools$log(), fixed = TRUE)))

  close_signing(signing)
  expect_equal(tools$search(), before)
  expect_false(file.exists(signing$dir))
})

test_that("every failure while the keychain is made undoes it", {
  for (step in c("create-keychain", "unlock-keychain", "set-keychain-settings", "import",
                 "set-key-partition-list")) {
    tools <- local_mac(CSC_LINK = fake_certificate(), CSC_KEY_PASSWORD = "hunter2")
    before <- tools$search()
    tools$fail(paste("security", step), "security: failed with hunter2")
    err <- expect_error(
      open_signing(resolve_signing(mac_config(), "mac"), verbose = FALSE),
      class = if (step == "import") "shinytauri_signing_certificate_unreadable" else
        "shinytauri_signing_keychain_failed"
    )
    expect_no_match(conditionMessage(err), "hunter2", fixed = TRUE)
    expect_equal(tools$search(), before)
    expect_length(list.files(tempdir(), "^shinytauri-signing-"), 0)
  }
})

test_that("a certificate without a usable identity stops", {
  tools <- local_mac(identity_listing(character(0), character(0), logical(0)),
                     APPLE_CERTIFICATE = fake_certificate())
  expect_error(open_signing(resolve_signing(mac_config(), "mac"), verbose = FALSE),
               class = "shinytauri_signing_certificate_unreadable")

  tools <- local_mac(APPLE_CERTIFICATE = fake_certificate())
  before <- tools$search()
  expect_error(open_signing(resolve_signing(mac_config(identity = "Other"), "mac"), verbose = FALSE),
               class = "shinytauri_signing_identity_mismatch")
  expect_equal(tools$search(), before)
})

test_that("only the temporary keychain leaves the search list, and one that stays is reported", {
  tools <- local_mac(CSC_LINK = fake_certificate())
  signing <- open_signing(resolve_signing(mac_config(), "mac"), verbose = FALSE)
  # Another program adds one meanwhile, and macOS spells ours differently.
  writeLines(c("/Users/me/other.keychain-db", file.path("/elsewhere", basename(signing$dir), basename(signing$keychain)),
               "/Users/me/Library/Keychains/login.keychain-db"), file.path(tools$dir, "search"))
  expect_no_warning(close_signing(signing))
  expect_equal(tools$search(), c("/Users/me/other.keychain-db",
                                 "/Users/me/Library/Keychains/login.keychain-db"))

  signing <- open_signing(resolve_signing(mac_config(), "mac"), verbose = FALSE)
  tools$fail("security delete-keychain", "no")
  expect_warning(close_signing(signing), class = "shinytauri_signing_keychain_left")
})

test_that("the search list is left alone when it cannot be read", {
  tools <- local_mac(CSC_LINK = fake_certificate())
  before <- tools$search()
  tools$fail("security list-keychains", "no")
  expect_error(open_signing(resolve_signing(mac_config(), "mac"), verbose = FALSE),
               class = "shinytauri_signing_keychain_failed")
  expect_equal(tools$search(), before)
})

# --- The keychain of a build that was killed ---

# A keychain as a build of process `pid` leaves it, made `age` seconds ago.
leftover_keychain <- function(dir, pid, age = 3600) {
  name <- sprintf("shinytauri-signing-%d-1f53abc", pid)
  dir.create(file.path(dir, name))
  file.create(file.path(dir, name, c(paste0(name, ".keychain-db"), "certificate.p12")))
  Sys.setFileTime(file.path(dir, name), Sys.time() - age)
  file.path(dir, name, paste0(name, ".keychain-db"))
}

test_that("a signed build removes the keychains of builds that were killed, and no other", {
  tools <- local_mac()
  dir <- withr::local_tempdir()
  killed <- leftover_keychain(dir, 101)
  running <- leftover_keychain(dir, 102)
  # The number now belongs to a program that started after the keychain was made.
  reused <- leftover_keychain(dir, 103)
  vanished <- leftover_keychain(dir, 104)
  unlink(dirname(vanished), recursive = TRUE)
  local_mocked_bindings(process_start = function(pid) {
    ages <- c("102" = 4000, "103" = 60, "104" = 4000)
    if (pid != 101) Sys.time() - ages[[as.character(pid)]]
  })

  # The user's own, with names that come close.
  dir.create(file.path(dir, "shinytauri-signing-101-mine"))
  users <- file.path(dir, c("shinytauri-signing.keychain-db", "shinytauri-signing-101-1f53abc.keychain-db",
                            "shinytauri-signing-101-mine/shinytauri-signing-101-mine.keychain-db",
                            "old-shinytauri-signing-101-1f53abc.keychain-db", "login.keychain-db"))
  file.create(users)
  writeLines(c(killed, users[1:2], running, users[3], reused, vanished, users[4:5]),
             file.path(tools$dir, "search"))

  expect_no_warning(open_signing(resolve_signing(mac_config(), "mac"), verbose = FALSE))
  expect_equal(tools$search(), c(users[1:2], running, users[3:5]))
  expect_true(all(file.exists(c(users, running))))
  expect_false(any(dir.exists(dirname(c(killed, reused)))))
})

test_that("the identity is never looked up in a temporary keychain", {
  tools <- local_mac()
  login <- tools$search()
  writeLines(c(leftover_keychain(withr::local_tempdir(), 101), login), file.path(tools$dir, "search"))
  resolve_signing(mac_config(), "mac")
  expect_equal(tools$log("security \\[find-identity\\]"),
               paste0("security [find-identity] [-p] [codesigning] [", login, "]"))
})

test_that("the temporary keychain names the process that made it", {
  local_mac(CSC_LINK = fake_certificate())
  signing <- open_signing(resolve_signing(mac_config(), "mac"), verbose = FALSE)
  withr::defer(close_signing(signing))
  expect_true(is_signing_keychain(signing$keychain))
  expect_equal(signing_keychain_pid(signing$keychain), Sys.getpid())
  # The next build of this process keeps it, since the process still runs.
  skip_if_not(file.exists("/bin/ps"))
  remove_leftover_keychains()
  expect_true(file.exists(signing$keychain))
})

test_that("process_start tells when a process started, and that one has ended", {
  skip_on_os("windows")
  ended <- processx::process$new("true")
  pid <- ended$get_pid()
  ended$wait()
  expect_null(process_start(pid))

  skip_if_not(file.exists("/bin/ps"))
  running <- processx::process$new("sleep", "30")
  withr::defer(running$kill())
  expect_lt(abs(as.numeric(difftime(process_start(running$get_pid()), Sys.time(), units = "secs"))), 5)
  expect_equal(elapsed_seconds(c("00:07", "03:02:01", "2-00:00:10")), c(7, 10921, 172810))
})

# --- Mach-O files ---

test_that("macho_type tells Mach-O files from others", {
  dir <- withr::local_tempdir()
  file <- function(name) file.path(dir, name)
  expect_equal(macho_type(write_macho(file("library"))), 6L)
  expect_equal(macho_type(write_macho(file("program"), type = 2)), 2L)
  expect_equal(macho_type(write_macho(file("big"), 2, c(0xfe, 0xed, 0xfa, 0xce))), 2L)

  universal <- function(magic, count, offset_at) {
    inner <- readBin(file("library"), "raw", 100)
    header <- as.raw(c(0xca, 0xfe, 0xba, magic, 0, 0, 0, count, rep(0, 40)))
    header[offset_at + 3] <- as.raw(48)
    writeBin(c(header, inner), file("universal"))
    macho_type(file("universal"))
  }
  expect_equal(universal(0xbe, 2, 17), 6L)
  expect_equal(universal(0xbf, 2, 21), 6L)
  # The same bytes with a version where the count is: a Java class.
  expect_equal(universal(0xbe, 52, 17), NA_integer_)

  for (bytes in list(raw(0), charToRaw("#!/bin/sh\n"), as.raw(c(0xcf, 0xfa, 0xed, 0xfe)))) {
    writeBin(bytes, file("other"))
    expect_equal(macho_type(file("other")), NA_integer_)
  }
})

test_that("find_macho_files takes libraries and programs, deepest first", {
  dir <- withr::local_tempdir()
  paths <- c("runtime/R/bin/exec/R", "runtime/R/lib/libR.dylib",
             "runtime/R/library/x/libs/x.so", "runtime/R/library/x/static.o")
  types <- c(2, 6, 8, 1)
  for (i in seq_along(paths)) write_macho(file.path(dir, paths[[i]]), types[[i]])
  writeLines("#!/bin/sh", file.path(dir, "runtime/R/bin/R"))
  if (.Platform$OS.type != "windows") {
    file.symlink("libR.dylib", file.path(dir, "runtime/R/lib/libR.4.dylib"))
  }
  found <- find_macho_files(dir)
  expect_equal(as.character(fs::path_rel(found$path, dir)), paths[c(3, 1, 2)])
  expect_equal(found$program, c(FALSE, TRUE, FALSE))
  expect_equal(nrow(find_macho_files(withr::local_tempdir())), 0)
})

# --- Entitlements ---

test_that("a program's own entitlements are kept, without get-task-allow", {
  fresh <- merge_entitlements()
  for (key in RUNTIME_ENTITLEMENTS) expect_match(fresh, paste0("<key>", key, "</key><true/>"), fixed = TRUE)

  own <- paste0("<?xml version=\"1.0\"?><plist version=\"1.0\"><dict>",
                "<key>com.apple.security.get-task-allow</key><true/>",
                "<key>com.apple.security.cs.allow-jit</key><false/>",
                "<key>com.example.nested</key><dict><key>a</key><true/></dict>",
                "</dict></plist>")
  merged <- merge_entitlements(own)
  expect_no_match(merged, "get-task-allow", fixed = TRUE)
  expect_match(merged, "<key>com.apple.security.cs.allow-jit</key><false/>", fixed = TRUE)
  expect_length(gregexpr("cs.allow-jit", merged, fixed = TRUE)[[1]], 1)
  expect_match(merged, "<key>com.example.nested</key><dict><key>a</key><true/></dict>", fixed = TRUE)
  expect_match(merged, "disable-library-validation", fixed = TRUE)
  expect_equal(merge_entitlements(""), fresh)
  # A program that has them all gets nothing more.
  expect_equal(merge_entitlements(fresh), fresh)
  skip_on_os(c("windows", "linux"))
  for (plist in c(fresh, merged)) {
    file <- withr::local_tempfile(lines = plist)
    expect_equal(processx::run("/usr/bin/plutil", c("-lint", file), error_on_status = FALSE)$status, 0)
  }
})

# --- Signing ---

local_runtime <- function(env = parent.frame()) {
  dir <- withr::local_tempdir(.local_envir = env)
  write_macho(file.path(dir, "runtime/R/bin/exec/R"), 2)
  write_macho(file.path(dir, "runtime/R/lib/libR.dylib"))
  writeLines("text", file.path(dir, "app.R"))
  dir
}

test_that("each file is signed with the hardened runtime and a timestamp", {
  tools <- local_mac()
  dir <- local_runtime()
  writeLines("<plist><dict><key>com.example.own</key><true/></dict></plist>",
             file.path(dir, "runtime/R/bin/exec/R.entitlements"))
  signing <- open_signing(resolve_signing(mac_config(), "mac"), verbose = FALSE)
  signed <- sign_macos_files(dir, signing, verbose = FALSE)

  expect_setequal(basename(signed), c("libR.dylib", "R"))
  calls <- tools$log("codesign \\[--force\\]")
  expect_length(calls, 2)
  expect_match(calls, paste0("[--sign] [", FAKE_HASH, "] [--options] [runtime] [--timestamp]"),
               fixed = TRUE)
  library <- grepl("libR.dylib]", calls, fixed = TRUE)
  expect_no_match(calls[library], "entitlements", fixed = TRUE)
  expect_match(calls[!library], "[--entitlements] [", fixed = TRUE)
  expect_match(tools$entitlements(), "com.example.own", fixed = TRUE)
  expect_match(tools$entitlements(), "disable-library-validation", fixed = TRUE)
})

test_that("a framework is signed after the program inside it", {
  tools <- local_mac()
  dir <- withr::local_tempdir()
  write_macho(file.path(dir, "R.framework/Versions/A/R"), 6)
  write_macho(file.path(dir, "R.framework/Versions/A/Helpers/tool"), 2)
  # At the same depth, a library comes first: an app holds its own.
  write_macho(file.path(dir, "R.framework/Versions/A/Helpers/tool.dylib"), 6)
  signing <- open_signing(resolve_signing(mac_config(), "mac"), verbose = FALSE)
  signed <- sign_macos_files(dir, signing, verbose = FALSE)
  expect_equal(basename(signed), c("tool.dylib", "tool", "R"))
  expect_equal(sub(".*/(.*)\\]$", "\\1", tools$log("codesign \\[--force\\]")),
               c("tool.dylib", "tool", "R"))
})

test_that("a folder with a wildcard in its name loses only its own debug symbols", {
  local_mac()
  root <- withr::local_tempdir()
  symbols <- file.path(root, c("app*", "app-other"), "x.so.dSYM")
  for (path in symbols) dir.create(path, recursive = TRUE)
  signing <- open_signing(resolve_signing(mac_config(), "mac"), verbose = FALSE)
  sign_macos_files(file.path(root, "app*"), signing, verbose = FALSE)
  expect_equal(dir.exists(symbols), c(FALSE, TRUE))
})

test_that("debug symbols are left out of a signed app", {
  tools <- local_mac()
  dir <- local_runtime()
  write_macho(file.path(dir, "runtime/R/lib/libR.dylib.dSYM/Contents/Resources/DWARF/libR.dylib"), 10)
  signing <- open_signing(resolve_signing(mac_config(), "mac"), verbose = FALSE)
  sign_macos_files(dir, signing, verbose = FALSE)
  expect_equal(list.files(file.path(dir, "runtime/R/lib")), "libR.dylib")
  expect_false(any(grepl("dSYM", tools$log(), fixed = TRUE)))
})

test_that("a file that cannot be signed, or is not signed as asked, stops", {
  tools <- local_mac()
  dir <- local_runtime()
  signing <- open_signing(resolve_signing(mac_config(), "mac"), verbose = FALSE)
  tools$no_timestamp()
  err <- expect_error(sign_macos_files(dir, signing, verbose = FALSE),
                      class = "shinytauri_signing_failed")
  expect_match(conditionMessage(err), "2 files are not signed", fixed = TRUE)

  tools$fail("codesign --verify", "invalid signature")
  expect_error(sign_macos_files(dir, signing, verbose = FALSE), class = "shinytauri_signing_failed")
  tools$fail("codesign --force", "errSecInternalComponent")
  expect_error(sign_macos_files(dir, signing, verbose = FALSE), class = "shinytauri_signing_failed")
})

test_that("only a timestamp failure is tried again", {
  tools <- local_mac()
  tools$fail("codesign --force", "The timestamp service is not available.")
  expect_error(run_codesign("--force", waits = c(0, 0)), class = "shinytauri_signing_failed")
  expect_length(tools$log("codesign"), 3)
  tools$fail("codesign --force", "no identity found")
  expect_error(run_codesign("--force", waits = c(0, 0)), class = "shinytauri_signing_failed")
  expect_length(tools$log("codesign"), 4)
})

# --- Builds ---

test_that("a signed macOS build signs the resources, then passes the identity to Tauri", {
  secrets <- c("hunter2-cert", "hunter2-notary", fake_certificate())
  tools <- local_mac(CSC_LINK = secrets[[3]], CSC_KEY_PASSWORD = secrets[[1]],
                     APPLE_ID = "me@example.com", APPLE_APP_SPECIFIC_PASSWORD = secrets[[2]],
                     APPLE_TEAM_ID = "TEAM123456")
  before <- tools$search()
  rec <- local_fake_tauri_build("mac", "arm64")
  appdir <- local_stub_app()
  write_macho(file.path(appdir, "tools", "helper"), 2)
  out <- file.path(withr::local_tempdir(), "tauri-app")
  texts <- capture_messages(build_tauri_app(
    appdir, out, app_name = "Demo App", runtime_strategy = "system", sign = TRUE, verbose = TRUE
  ))

  call <- Filter(function(call) call$args[[1]] == "build", rec$calls)[[1]]
  expect_equal(call$env[["APPLE_SIGNING_IDENTITY"]], FAKE_HASH)
  expect_equal(call$env[["APPLE_PASSWORD"]], secrets[[2]])
  # Tauri would import the certificate into a keychain of its own.
  expect_false(any(c("APPLE_CERTIFICATE", "CSC_LINK", "CSC_KEY_PASSWORD") %in% names(call$env)))
  conf <- jsonlite::read_json(file.path(out, "src-tauri", "tauri.conf.json"))
  expect_equal(conf$bundle$macOS$signingIdentity, FAKE_IDENTITY)
  expect_true(conf$bundle$macOS$hardenedRuntime)
  expect_equal(conf$bundle$macOS$entitlements, "entitlements.plist")

  # The resources are signed in the project, and the app is checked at the end.
  expect_match(tools$log("codesign \\[--force\\]"), "/resources/.*helper\\]", all = FALSE)
  expect_match(tools$log("codesign"), "\\[--verify\\] \\[--deep\\] \\[--strict\\] .*\\.app\\]", all = FALSE)

  expect_equal(tools$search(), before)
  expect_length(list.files(tempdir(), "^shinytauri-signing-"), 0)
  expect_no_secret(
    all_text(out, c(messages = paste(texts, collapse = ""),
                    args = paste(unlist(lapply(rec$calls, `[[`, "args")), collapse = " "),
                    log = paste(tools$log(), collapse = "\n"))),
    secrets
  )
})

test_that("a build that fails removes the keychain, and an unsigned one signs nothing", {
  tools <- local_mac(CSC_LINK = fake_certificate())
  before <- tools$search()
  rec <- local_fake_tauri_build("mac", "arm64")
  local_mocked_bindings(tauri_build_bundles = function(...) stop("the build failed"))
  appdir <- local_stub_app()
  write_macho(file.path(appdir, "helper"), 2)
  build <- function(sign) {
    build_tauri_app(appdir, file.path(withr::local_tempdir(), "tauri-app"), app_name = "Demo App",
                    runtime_strategy = "system", sign = sign, verbose = FALSE)
  }
  expect_error(build(TRUE), class = "shinytauri_build_failed")
  expect_equal(tools$search(), before)
  expect_length(list.files(tempdir(), "^shinytauri-signing-"), 0)

  calls <- length(tools$log())
  expect_error(build(FALSE), class = "shinytauri_build_failed")
  expect_length(tools$log(), calls)
})
