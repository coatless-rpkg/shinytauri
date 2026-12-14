# Fakes for the signing tests: stand-ins for codesign, security and xcrun
# that write down how they were called, and the credentials to look for
# afterwards.

# Unset every variable a signed build reads, then set the given ones, so the
# tests do not depend on this machine's environment.
local_signing_env <- function(..., env = parent.frame()) {
  vars <- unique(c(SIGNING_ENV_VARS, SECRET_ENV_VARS, "TAURI_WINDOWS_SIGNTOOL_PATH"))
  withr::local_envvar(stats::setNames(rep(NA_character_, length(vars)), vars),
                      .local_envir = env)
  withr::local_envvar(list(...), .local_envir = env)
}

# The text of something that looks like a .p12 file: an ASN.1 sequence.
fake_certificate <- function() {
  jsonlite::base64_enc(as.raw(c(0x30, 0x82, rep(1:100, 3))))
}

FAKE_HASH <- strrep("A1", 20)
FAKE_IDENTITY <- "Developer ID Application: Test (TEAM123456)"

# What `security find-identity -p codesigning` prints. `trusted` says which
# identities are also listed as valid.
identity_listing <- function(names = FAKE_IDENTITY, hashes = FAKE_HASH,
                             trusted = rep(TRUE, length(names))) {
  row <- function(keep, note = "") {
    if (!any(keep)) return(character(0))
    sprintf("  %d) %s \"%s\"%s", seq_len(sum(keep)), hashes[keep], names[keep], note)
  }
  c("", "Policy: Code Signing", "  Matching identities",
    row(trusted), row(!trusted, " (CSSMERR_TP_NOT_TRUSTED)"),
    sprintf("     %d identities found", length(names)), "",
    "  Valid identities only", row(trusted),
    sprintf("     %d valid identities found", sum(trusted)))
}

# Put fake Apple tools in place of those in /usr/bin. Each call adds a line
# `<tool> <arguments>` to `log`; what `security -i` reads goes to `stdin`. The
# fakes keep the keychain search list in `search`, find the identities in
# `identities`, and fail when `fail` holds a file named after the tool and its
# first argument, printing that file.
local_fake_apple_tools <- function(identities = identity_listing(),
                                   env = parent.frame()) {
  testthat::skip_on_os("windows")
  dir <- withr::local_tempdir(.local_envir = env)
  at <- function(...) file.path(dir, ...)
  dir.create(at("fail"))
  writeLines(identities, at("identities"))
  writeLines("/Users/me/Library/Keychains/login.keychain-db", at("search"))
  file.create(at("log"), at("stdin"))

  script <- function(name, lines) {
    writeLines(c(
      "#!/bin/sh",
      paste0("dir='", dir, "'"),
      paste0("printf '%s' '", name, "' >> \"$dir/log\""),
      "for a in \"$@\"; do printf ' [%s]' \"$a\" >> \"$dir/log\"; done",
      "echo >> \"$dir/log\"",
      paste0("failure=\"$dir/fail/", name, " $1\""),
      "if [ -f \"$failure\" ]; then cat \"$failure\" >&2; exit 1; fi",
      lines
    ), at(name))
    Sys.chmod(at(name), "0755")
  }
  script("security", c(
    "case \"$1\" in",
    "  -i) read -r line; printf '%s\\n' \"$line\" >> \"$dir/stdin\"",
    "      set -- $line; command=$1",
    "      for path in \"$@\"; do :; done",
    "      path=${path#\\\"}; path=${path%\\\"}",
    "      failure=\"$dir/fail/security $command\"",
    "      if [ -f \"$failure\" ]; then cat \"$failure\" >&2; exit 1; fi",
    "      if [ \"$command\" = create-keychain ]; then touch \"$path\"; fi ;;",
    "  list-keychains)",
    "      if [ \"$4\" = -s ]; then shift 4; : > \"$dir/search\"",
    "        for a in \"$@\"; do printf '%s\\n' \"$a\" >> \"$dir/search\"; done",
    "      else while read -r a; do printf '    \"%s\"\\n' \"$a\"; done < \"$dir/search\"; fi ;;",
    "  find-identity) cat \"$dir/identities\" ;;",
    "  delete-keychain) rm -f \"$2\" ;;",
    "esac"
  ))
  script("codesign", c(
    "identity=$(sed -n 's/.*\"\\(.*\\)\".*/\\1/p' \"$dir/identities\" | head -1)",
    "case \"$1 $2\" in",
    "  '-d --entitlements') eval file=\\${$#}; cat \"$file.entitlements\" 2>/dev/null || exit 1 ;;",
    "  '-d -vv') shift 2",
    "    for file in \"$@\"; do",
    "      echo \"Executable=$file\" >&2",
    "      echo 'CodeDirectory v=20500 size=1 flags=0x10000(runtime) hashes=1+2' >&2",
    "      echo \"Authority=$identity\" >&2",
    "      if [ ! -f \"$dir/no-timestamp\" ]; then echo 'Timestamp=now' >&2; fi",
    "    done ;;",
    "  --force*) previous=''",
    "    for a in \"$@\"; do",
    "      if [ \"$previous\" = --entitlements ]; then cat \"$a\" >> \"$dir/entitlements\"; fi",
    "      previous=$a",
    "    done ;;",
    "esac"
  ))
  script("xcrun", character(0))
  testthat::local_mocked_bindings(apple_tool = function(name) at(name), .env = env)
  list(
    dir = dir,
    log = function(tool = "") {
      grep(paste0("^", tool), readLines(at("log")), value = TRUE)
    },
    stdin = function() readLines(at("stdin")),
    search = function() readLines(at("search")),
    entitlements = function() paste(readLines(at("entitlements"), warn = FALSE), collapse = "\n"),
    fail = function(call, text) writeLines(text, at("fail", call)),
    no_timestamp = function() file.create(at("no-timestamp"))
  )
}

# A file that starts like a Mach-O file of the given type: 2 for a program,
# 6 for a library, 8 for a loadable bundle, 1 for an object file.
write_macho <- function(path, type = 6, magic = c(0xcf, 0xfa, 0xed, 0xfe)) {
  dir.create(dirname(path), recursive = TRUE, showWarnings = FALSE)
  little <- magic[1] %in% c(0xcf, 0xce)
  number <- function(x) if (little) c(x, 0, 0, 0) else c(0, 0, 0, x)
  writeBin(as.raw(c(magic, number(12), number(0), number(type), rep(0, 40))), path)
  path
}

# Every file under `dir`, and what `texts` holds, as one string each, read as
# bytes so that a secret is found in any kind of file.
all_text <- function(dir, texts = character()) {
  files <- list.files(dir, recursive = TRUE, all.files = TRUE, full.names = TRUE)
  contents <- vapply(files, function(file) {
    bytes <- readBin(file, "raw", file.size(file))
    rawToChar(bytes[bytes != as.raw(0)])
  }, character(1))
  c(contents, files = paste(files, collapse = "\n"), texts)
}

expect_no_secret <- function(texts, secrets) {
  for (secret in secrets) {
    found <- grepl(secret, texts, fixed = TRUE, useBytes = TRUE)
    testthat::expect_equal(names(texts)[found], character(0), info = secret)
  }
}
