# The key pair that signs updates: making one, reading the public key from the
# configuration and the private key from the environment, and checking that the
# two belong together.

test_that("the key number is read from what the Tauri CLI writes", {
  # A public key and a signature that cargo-tauri 2.13.0 made.
  key <- paste0(
    "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDBFQTUzQjhBMUM3MDk0RDcK",
    "UldUWGxIQWNpanVsRHM2cVVEZXB3N1ZlMWpUblNPREUweXZGTmlrcmJuaWZNQzZCU3J4ZmgyS3gK"
  )
  signature <- paste0(
    "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRhdXJpIHNlY3JldCBrZXkKUlVUWGxI",
    "QWNpanVsRHJMcWI3cG1XMngwbllaSU1nOHhrZzI3STNqS094aFhEbzlXelJ1aC9vKzl4ekNSSFE2",
    "NDQyZUd0RWxUVWNmMzRQVE4xaVJ3K2V2UGFKUWowdnhaMFFJPQp0cnVzdGVkIGNvbW1lbnQ6IHRp",
    "bWVzdGFtcDoxNzk3MjI5NTc5CWZpbGU6Zi50eHQKKzRjR1hRWUNtRTJUQ3pUS2VJR2V3LytNMHA3",
    "OFg5ZnBYbWxLWFdoQ2VKaHM4TWlZdFduZm1NeTFKaEFwU0lqaXBQNjBtV2dPcGp2c014WE1BaXIv",
    "QWc9PQo="
  )
  # The comment in the key has the number too, its last byte first.
  comment <- sub("\n.*", "", rawToChar(decode_base64(key)))
  number <- tolower(sub(".*: ", "", comment))
  reversed <- paste(rev(strsplit(number, "(?<=..)", perl = TRUE)[[1]]), collapse = "")
  expect_identical(minisign_key_number(key, "Ed"), reversed)
  expect_identical(minisign_key_number(signature, "ED"), reversed)
  expect_null(minisign_key_number(key, "ED"))
  expect_null(minisign_key_number(signature, "Ed"))
  expect_false(is_update_key(key))
})

# --- The public key ---

test_that("updates.pubkey takes the key's text or the path of its file", {
  app <- withr::local_tempdir()
  key <- fake_update_pubkey()
  writeLines(key, file.path(app, "app.key.pub"))
  read <- function(value, base = app) {
    resolve_update_pubkey(update_settings(pubkey = value), base)$updates$pubkey
  }
  expect_identical(read(key), key)
  expect_identical(read(paste0("\n ", key, "\n")), key)
  expect_identical(read("app.key.pub"), key)
  expect_identical(read(file.path(app, "app.key.pub"), base = tempdir()), key)
})

test_that("a missing public key waits for the build", {
  config <- update_settings()
  config$updates$pubkey <- NULL
  expect_identical(resolve_update_pubkey(config, "."), config)
  # Nor is a key read while updates are off.
  off <- list(updates = list(enabled = FALSE, pubkey = "no/such/file.pub"))
  expect_identical(resolve_update_pubkey(off, "."), off)
})

test_that("updates.pubkey stops for anything that is not a public key", {
  app <- withr::local_tempdir()
  writeLines("not a key", file.path(app, "notes.txt"))
  writeLines(fake_update_signature(), file.path(app, "file.sig"))
  for (bad in list("", 12, TRUE, c("a", "b"), list(a = 1), "no/such/file.pub", "notes.txt",
                   "file.sig", "bm90IGEga2V5")) {
    expect_error(resolve_update_pubkey(update_settings(pubkey = bad), app),
                 class = "shinytauri_update_pubkey_invalid")
  }
})

test_that("a private key in the place of the public key is never shown", {
  app <- withr::local_tempdir()
  secret <- fake_update_key()
  writeLines(secret, file.path(app, "app.key"))
  for (value in c(secret, "app.key")) {
    err <- expect_error(resolve_update_pubkey(update_settings(pubkey = value), app),
                        class = "shinytauri_update_pubkey_invalid")
    expect_match(conditionMessage(err), "private key", fixed = TRUE)
    expect_no_secret(c(message = conditionMessage(err)), secret)
  }
})

test_that("a key's text is never tried as a path, however long the folder's name is", {
  # fs stops for a path that is too long, on Windows from 260 characters on.
  folder <- paste0("/", strrep("folder/", 125))
  expect_identical(read_update_pubkey(fake_update_pubkey(), folder), fake_update_pubkey())
  secret <- fake_update_key()
  err <- expect_error(read_update_pubkey(secret, folder), class = "shinytauri_update_pubkey_private")
  expect_no_secret(c(message = conditionMessage(err)), secret)
  # Nor does a private key with a part missing show itself.
  broken <- substr(secret, 5, 300)
  err <- expect_error(read_update_pubkey(broken, folder), class = "shinytauri_update_pubkey_invalid")
  expect_no_secret(c(message = conditionMessage(err)), broken)
})

# --- A private key in the app folder ---

test_that("a private key is found wherever the copy of the app would take it from", {
  app <- withr::local_tempdir()
  elsewhere <- withr::local_tempdir()
  key <- fake_update_key()
  writeLines("library(shiny)", file.path(app, "app.R"))
  writeLines(fake_update_pubkey(), file.path(app, "app.key.pub"))
  writeLines(fake_update_signature(), file.path(app, "app.sig"))
  expect_equal(update_key_files(app), character(0))
  expect_equal(update_key_files(file.path(app, "no-such-folder")), character(0))

  dir.create(file.path(app, "www", ".private"), recursive = TRUE)
  writeLines(key, file.path(app, "www", ".private", "copy.txt"))
  writeLines(c("OTHER=1", paste0("TAURI_SIGNING_PRIVATE_KEY=\"", key, "\"")), file.path(app, ".Renviron"))
  found <- c(".Renviron", "www/.private/copy.txt")
  expect_setequal(update_key_files(app), file.path(app, found))

  skip_on_os("windows")
  # The copy follows links, to a file and to a folder.
  writeLines(key, file.path(elsewhere, "app.key"))
  file.symlink(file.path(elsewhere, "app.key"), file.path(app, "linked.key"))
  file.symlink(elsewhere, file.path(app, "linked"))
  file.symlink("/no/such/file", file.path(app, "dangling"))
  expect_setequal(update_key_files(app), file.path(app, c(found, "linked.key", "linked/app.key")))
})

# --- What a build needs ---

test_that("a build without updates needs no key", {
  local_signing_env()
  expect_null(resolve_updates(list()))
  expect_null(resolve_updates(list(updates = list(enabled = FALSE))))
})

test_that("a build with updates needs both keys, and the errors name the function that makes them", {
  local_update_key()
  config <- update_settings()
  config$updates$pubkey <- NULL
  err <- expect_error(resolve_updates(config), class = "shinytauri_update_pubkey_missing")
  expect_match(conditionMessage(err), "generate_update_keys", fixed = TRUE)

  for (unset in c(NA, "")) {
    local_update_key(unset)
    err <- expect_error(resolve_updates(update_settings()), class = "shinytauri_update_key_missing")
    expect_match(conditionMessage(err), "generate_update_keys", fixed = TRUE)
  }
})

test_that("the private key is its text or a path, and always has a password set", {
  path <- withr::local_tempfile(fileext = ".key")
  writeLines(fake_update_key(), path)
  for (value in c(fake_update_key(), path)) {
    local_update_key(value)
    updates <- resolve_updates(update_settings())
    expect_identical(updates$pubkey, fake_update_pubkey())
    # The CLI would ask for a password that is not set.
    expect_identical(updates$env, c(TAURI_SIGNING_PRIVATE_KEY = fake_update_key(),
                                    TAURI_SIGNING_PRIVATE_KEY_PASSWORD = ""))
  }
  local_signing_env(TAURI_SIGNING_PRIVATE_KEY_PATH = path,
                    TAURI_SIGNING_PRIVATE_KEY_PASSWORD = "hunter2")
  expect_identical(resolve_updates(update_settings())$env,
                   c(TAURI_SIGNING_PRIVATE_KEY = fake_update_key(),
                     TAURI_SIGNING_PRIVATE_KEY_PASSWORD = "hunter2"))
})

test_that("a private key that cannot be read is not shown", {
  broken <- sub("^.{10}", "", fake_update_key())
  for (value in c(broken, fake_update_pubkey(), "/no/such/app.key")) {
    local_update_key(value)
    err <- expect_error(resolve_updates(update_settings()),
                        class = "shinytauri_update_key_unreadable")
    expect_no_secret(c(message = conditionMessage(err)), value)
  }
})

test_that("GitHub updates need an owner and a repository", {
  local_update_key()
  for (github in list(list(), list(owner = "me"), list(repo = "demo"),
                      list(owner = "me/you", repo = "demo"), list(owner = "me", repo = "a b"),
                      list(owner = c("a", "b"), repo = "demo"))) {
    config <- update_settings()
    config$updates$github <- github
    expect_error(resolve_updates(config), class = "shinytauri_update_repository_invalid")
  }
  # YAML reads an unquoted 2048 as a number.
  config <- update_settings(github = list(owner = "me", repo = 2048L))
  expect_no_error(resolve_updates(config))
})

test_that("a private repository stops while updates are on", {
  private <- update_settings(github = list(private = TRUE))
  expect_error(check_update_settings(private), class = "shinytauri_update_private_repository")
  private$updates$enabled <- FALSE
  expect_no_error(check_update_settings(private))
  # The generic provider does not read the GitHub settings.
  generic <- update_settings(provider = "generic", generic = list(url = "https://a.example/"),
                             github = list(private = TRUE))
  expect_no_error(check_update_settings(generic))
})

# --- The check before the build ---

test_that("a test signature tells whether the two keys belong together", {
  local_update_key(password = "hunter2")
  rec <- local_fake_signer()
  updates <- resolve_updates(update_settings())
  expect_no_error(check_update_key(updates, "/fake/cargo-tauri"))

  call <- rec$calls[[1]]
  expect_equal(call$args[1:2], c("signer", "sign"))
  expect_equal(call$env[["TAURI_SIGNING_PRIVATE_KEY_PASSWORD"]], "hunter2")
  # The CLI refuses a key and a path to one together.
  expect_false("TAURI_SIGNING_PRIVATE_KEY_PATH" %in% names(call$env))
  expect_no_secret(c(args = paste(call$args, collapse = " ")), c("hunter2", fake_update_key()))
  expect_false(file.exists(call$args[[length(call$args)]]))

  local_fake_signer(number = 2)
  expect_error(check_update_key(updates, "/fake/cargo-tauri"),
               class = "shinytauri_update_key_mismatch")
})

test_that("a key that cannot sign stops without showing it", {
  local_update_key(password = "hunter2")
  local_fake_signer(fail = paste("Error incorrect password hunter2 for", fake_update_key()))
  err <- expect_error(check_update_key(resolve_updates(update_settings()), "/fake/cargo-tauri"),
                      class = "shinytauri_update_key_refused")
  expect_match(conditionMessage(err), "incorrect password ****", fixed = TRUE)
  expect_no_secret(c(message = conditionMessage(err)), c("hunter2", fake_update_key()))
})

test_that("a key given as a path is hidden too", {
  path <- withr::local_tempfile()
  writeLines(fake_update_key(), path)
  local_update_key(path)
  env <- resolve_updates(update_settings())$env
  text <- paste("The key", fake_update_key(), "in", path)
  expect_identical(mask_secrets(text, env), paste("The key **** in", path))
})

# --- generate_update_keys() ---

local_key_generator <- function(..., env = parent.frame()) {
  testthat::local_mocked_bindings(ensure_tauri_cli = function(verbose = TRUE) "/fake/cargo-tauri",
                                  .env = env)
  local_fake_signer(..., env = env)
}

test_that("generate_update_keys writes a key pair and returns the public key", {
  local_signing_env()
  rec <- local_key_generator()
  path <- file.path(withr::local_tempdir(), "keys", "app.key")
  texts <- capture_messages(key <- generate_update_keys(path))

  expect_identical(key, fake_update_pubkey())
  expect_identical(readLines(path, warn = FALSE), fake_update_key())
  expect_contains(rec$calls[[1]]$args, "--ci")
  expect_false(any(grepl("password", rec$calls[[1]]$args)))
  shown <- paste(texts, collapse = "")
  expect_match(shown, "updates.pubkey", fixed = TRUE)
  expect_match(gsub("\\s", "", shown), fake_update_pubkey(), fixed = TRUE)
  expect_no_secret(c(shown = gsub("\\s", "", shown)), fake_update_key())
  skip_on_os("windows")
  expect_equal(as.character(file.mode(path)), "600")
  expect_equal(as.character(file.mode(dirname(path))), "700")
})

test_that("the password comes from the argument, or from the variable a build reads", {
  local_signing_env(TAURI_SIGNING_PRIVATE_KEY_PASSWORD = "from-env")
  rec <- local_key_generator()
  dir <- withr::local_tempdir()
  texts <- capture_messages({
    generate_update_keys(file.path(dir, "a.key"), password = "-from-argument")
    generate_update_keys(file.path(dir, "b.key"))
  })
  expect_contains(rec$calls[[1]]$args, "--password=-from-argument")
  expect_contains(rec$calls[[2]]$args, "--password=from-env")
  expect_no_secret(c(shown = paste(texts, collapse = "")), c("from-argument", "from-env"))
  for (bad in list(1, NA_character_, c("a", "b"), "")) {
    expect_error(generate_update_keys(file.path(dir, "c.key"), password = bad),
                 class = "shinytauri_update_key_password_invalid")
  }
})

test_that("generate_update_keys never overwrites a key", {
  local_signing_env()
  rec <- local_key_generator()
  dir <- withr::local_tempdir()
  for (file in c("a.key", "b.key.pub")) {
    writeLines("kept", file.path(dir, file))
    expect_error(generate_update_keys(file.path(dir, sub("\\.pub$", "", file)), verbose = FALSE),
                 class = "shinytauri_update_key_exists")
    expect_equal(readLines(file.path(dir, file)), "kept")
  }
  expect_length(rec$calls, 0)
})

test_that("generate_update_keys keeps the key out of the app folder", {
  local_signing_env()
  rec <- local_key_generator()
  for (file in c("_shinytauri.yml", "app.R", "server.R", "ui.R", "app.py")) {
    app <- withr::local_tempdir()
    writeLines("", file.path(app, file))
    for (path in c("app.key", "secrets/app.key")) {
      expect_error(generate_update_keys(file.path(app, path), verbose = FALSE),
                   class = "shinytauri_update_key_in_app")
    }
    expect_false(dir.exists(file.path(app, "secrets")))
  }
  expect_length(rec$calls, 0)
})

test_that("a link into the app folder is the app folder", {
  skip_on_os("windows")
  local_signing_env()
  local_key_generator()
  app <- withr::local_tempdir()
  writeLines("", file.path(app, "app.R"))
  link <- file.path(withr::local_tempdir(), "link")
  file.symlink(app, link)
  expect_error(generate_update_keys(file.path(link, "app.key"), verbose = FALSE),
               class = "shinytauri_update_key_in_app")
})

test_that("a key goes into a git repository only where git ignores it", {
  skip_if_not(nzchar(Sys.which("git")), "git is not installed")
  local_signing_env()
  local_key_generator()
  repo <- withr::local_tempdir()
  processx::run("git", c("init", "--quiet", repo))
  expect_error(generate_update_keys(file.path(repo, "app.key"), verbose = FALSE),
               class = "shinytauri_update_key_not_ignored")
  expect_error(generate_update_keys(file.path(repo, "new", "app.key"), verbose = FALSE),
               class = "shinytauri_update_key_not_ignored")
  expect_equal(list.files(repo), character(0))

  # What git does is the test, not what the file says: `!` takes it back.
  writeLines(c("*.key", "!new/app.key"), file.path(repo, ".gitignore"))
  expect_error(generate_update_keys(file.path(repo, "new", "app.key"), verbose = FALSE),
               class = "shinytauri_update_key_not_ignored")
  expect_no_error(generate_update_keys(file.path(repo, "app.key"), verbose = FALSE))
})

test_that("without git, a repository is not a place for a key", {
  local_signing_env()
  local_key_generator()
  repo <- withr::local_tempdir()
  dir.create(file.path(repo, ".git"))
  writeLines("*.key", file.path(repo, ".gitignore"))
  local_mocked_bindings(run_command_safe = function(...) list(status = 1L, stdout = "", stderr = ""))
  expect_error(generate_update_keys(file.path(repo, "app.key"), verbose = FALSE),
               class = "shinytauri_update_key_not_ignored")
})

test_that("a failed key generation does not show the password", {
  local_signing_env()
  local_key_generator(fail = "error: unexpected value in --password=hunter2")
  err <- expect_error(
    generate_update_keys(file.path(withr::local_tempdir(), "a.key"), password = "hunter2"),
    class = "shinytauri_update_key_failed"
  )
  expect_match(conditionMessage(err), "--password=****", fixed = TRUE)
  expect_no_secret(c(message = conditionMessage(err)), "hunter2")
})

test_that("an error does not show the password that was typed in the call", {
  local_signing_env()
  local_key_generator(fail = "error: no")
  dir <- withr::local_tempdir()
  writeLines("kept", file.path(dir, "old.key"))
  errors <- list(
    expect_error(generate_update_keys("a.pub", password = "hunter2")),
    expect_error(generate_update_keys(file.path(dir, "old.key"), password = "hunter2")),
    expect_error(generate_update_keys(file.path(dir, "new.key"), password = "hunter2"))
  )
  local_mocked_bindings(run_update_signer = function(cli, args, env) stop("cannot start ", args[[6]]))
  errors <- c(errors, list(
    expect_error(generate_update_keys(file.path(dir, "new.key"), password = "hunter2"),
                 class = "shinytauri_update_key_failed")
  ))
  for (err in errors) {
    # Rscript prints the backtrace, which has the calls.
    expect_s3_class(err$trace, "rlang_trace")
    shown <- c(format(err, backtrace = TRUE), deparse(err$trace$call), deparse(err$call))
    expect_no_secret(c(shown = paste(shown, collapse = "\n")), "hunter2")
  }
})

test_that("generate_update_keys needs a path", {
  for (bad in list(NULL, "", NA_character_, 1, c("a", "b"))) {
    expect_error(generate_update_keys(bad), class = "shinytauri_update_key_path_invalid")
  }
})
