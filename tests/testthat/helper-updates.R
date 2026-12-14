# Fakes for the update tests: keys and signatures that have the form of real
# ones, each made from a number, so that a test says which key signed what.

# Base64 on one line; jsonlite breaks long ones.
base64_line <- function(bytes) gsub("\n", "", jsonlite::base64_enc(bytes))

# The base64 text of a file of these lines, as Tauri writes keys and signatures.
tauri_key_text <- function(...) {
  base64_line(charToRaw(paste0(c(...), "\n", collapse = "")))
}

fake_update_pubkey <- function(number = 1) {
  bytes <- c(charToRaw("Ed"), as.raw(rep(number, 8)), as.raw(101:132))
  tauri_key_text("untrusted comment: minisign public key: FAKE", base64_line(bytes))
}

fake_update_key <- function(number = 1) {
  bytes <- c(charToRaw("EdScB2"), as.raw(rep(number, 152)))
  tauri_key_text("untrusted comment: rsign encrypted secret key", base64_line(bytes))
}

fake_update_signature <- function(number = 1, file = "file") {
  bytes <- c(charToRaw("ED"), as.raw(rep(number, 8)), as.raw(rep(7, 64)))
  tauri_key_text("untrusted comment: signature from tauri secret key",
                 base64_line(bytes),
                 paste0("trusted comment: timestamp:1\tfile:", file),
                 base64_line(as.raw(rep(9, 64))))
}

# The update settings of a configuration, for GitHub unless told otherwise.
update_settings <- function(..., pubkey = fake_update_pubkey()) {
  settings <- list(enabled = TRUE, provider = "github",
                   github = list(owner = "me", repo = "demo"), pubkey = pubkey)
  list(updates = utils::modifyList(settings, list(...)))
}

# Set the private update key and its password, and unset the other credentials.
local_update_key <- function(key = fake_update_key(), password = NA,
                             env = parent.frame()) {
  local_signing_env(TAURI_SIGNING_PRIVATE_KEY = key,
                    TAURI_SIGNING_PRIVATE_KEY_PASSWORD = password, env = env)
}

# Replace `cargo-tauri signer`. `generate` writes a key pair, and `sign` a
# signature of key `number`; with `fail`, both fail with that text. Returns the
# environment whose `calls` holds list(args, env) for each run.
local_fake_signer <- function(number = 1, fail = NULL, env = parent.frame()) {
  rec <- new.env()
  rec$calls <- list()
  testthat::local_mocked_bindings(
    run_update_signer = function(cli, args, env) {
      rec$calls[[length(rec$calls) + 1L]] <- list(args = args, env = env)
      if (!is.null(fail)) return(list(status = 1L, stdout = "", stderr = fail))
      if (args[[2]] == "sign") {
        file <- args[[length(args)]]
        writeLines(fake_update_signature(number, basename(file)), paste0(file, ".sig"), sep = "")
      } else {
        path <- args[[which(args == "-w") + 1L]]
        writeLines(fake_update_key(number), path, sep = "")
        writeLines(fake_update_pubkey(number), paste0(path, ".pub"), sep = "")
      }
      list(status = 0L, stdout = "", stderr = "")
    },
    .env = env
  )
  invisible(rec)
}
