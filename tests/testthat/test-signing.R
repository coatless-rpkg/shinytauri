# tests/testthat/test-signing.R

test_that("SHINYTAURI_DEFAULTS contains signing defaults", {
  expect_true("signing" %in% names(SHINYTAURI_DEFAULTS))
  expect_false(SHINYTAURI_DEFAULTS$signing$sign)
  expect_null(SHINYTAURI_DEFAULTS$signing$mac$identity)
  expect_null(SHINYTAURI_DEFAULTS$signing$mac$team_id)
  expect_false(SHINYTAURI_DEFAULTS$signing$mac$notarize)
  expect_null(SHINYTAURI_DEFAULTS$signing$win$certificate_file)
  expect_false(SHINYTAURI_DEFAULTS$signing$linux$gpg_sign)
})

test_that("default_config includes signing section", {
  cfg <- default_config()
  expect_true("signing" %in% names(cfg))
  expect_false(cfg$signing$sign)
})

# --- validate_signing_config tests ---

# Unset every variable electron-builder reads for notarization, then set the
# given ones, so the checks do not depend on the machine's environment.
local_notarization_env <- function(..., .local_envir = parent.frame()) {
  vars <- c("APPLE_ID", "APPLE_APP_SPECIFIC_PASSWORD", "APPLE_TEAM_ID",
            "APPLE_API_KEY", "APPLE_API_KEY_ID", "APPLE_API_ISSUER",
            "APPLE_KEYCHAIN", "APPLE_KEYCHAIN_PROFILE")
  unset <- as.list(stats::setNames(rep(NA_character_, length(vars)), vars))
  withr::local_envvar(utils::modifyList(unset, list(...)),
                      .local_envir = .local_envir)
}

# A signed macOS config with an identity, so only notarization can warn.
mac_signing_config <- function(...) {
  list(signing = list(
    sign = TRUE,
    mac = list(identity = "Developer ID Application: Test", ...)
  ))
}

test_that("validate_signing_config warns that an Apple ID without a team ID fails notarization", {
  local_notarization_env(APPLE_ID = "dev@example.com",
                         APPLE_APP_SPECIFIC_PASSWORD = "not-a-password")

  w <- expect_warning(
    validate_signing_config(mac_signing_config(), platform = "mac"),
    "no Apple team ID, so notarization will fail"
  )
  expect_match(conditionMessage(w), "signing.mac.team_id", fixed = TRUE)
  expect_match(conditionMessage(w), "APPLE_TEAM_ID", fixed = TRUE)
})

test_that("validate_signing_config takes the team ID from the config or APPLE_TEAM_ID", {
  local_notarization_env(APPLE_ID = "dev@example.com",
                         APPLE_APP_SPECIFIC_PASSWORD = "not-a-password")
  expect_silent(validate_signing_config(
    mac_signing_config(team_id = "TEAM123456"), platform = "mac"
  ))

  withr::local_envvar(APPLE_TEAM_ID = "ENVTEAM123")
  expect_silent(validate_signing_config(mac_signing_config(), platform = "mac"))
})

test_that("validate_signing_config names a missing Apple ID credential", {
  local_notarization_env(APPLE_ID = "dev@example.com",
                         APPLE_TEAM_ID = "ENVTEAM123")

  expect_warning(
    validate_signing_config(mac_signing_config(), platform = "mac"),
    "APPLE_APP_SPECIFIC_PASSWORD`? is not set, so notarization"
  )
})

test_that("validate_signing_config accepts an API key or keychain profile without a team ID", {
  local_notarization_env(APPLE_API_KEY = "/keys/AuthKey_KEYID12345.p8",
                         APPLE_API_KEY_ID = "KEYID12345",
                         APPLE_API_ISSUER = "issuer-id")
  expect_silent(validate_signing_config(mac_signing_config(), platform = "mac"))

  local_notarization_env(APPLE_KEYCHAIN_PROFILE = "notary-profile")
  expect_silent(validate_signing_config(mac_signing_config(), platform = "mac"))
})

test_that("validate_signing_config names missing API key variables", {
  local_notarization_env(APPLE_API_KEY = "/keys/AuthKey_KEYID12345.p8")

  expect_warning(
    validate_signing_config(mac_signing_config(), platform = "mac"),
    "APPLE_API_KEY_ID`? and `?APPLE_API_ISSUER`? are not set, so notarization"
  )
})

test_that("validate_signing_config warns that notarization is skipped without credentials", {
  local_notarization_env()

  w <- expect_warning(
    validate_signing_config(
      mac_signing_config(team_id = "TEAM123456", notarize = TRUE),
      platform = "mac"
    ),
    "no notarization credentials, so notarization will be skipped"
  )
  expect_match(conditionMessage(w), "APPLE_ID", fixed = TRUE)
  expect_match(conditionMessage(w), "APPLE_API_KEY", fixed = TRUE)
})

test_that("validate_signing_config follows its sign argument over signing.sign", {
  local_no_tauri_lookup()
  local_notarization_env()

  # export(sign = TRUE) signs even when the config leaves signing.sign off
  config <- list(signing = list(
    mac = list(identity = "Developer ID Application: Test")
  ))
  expect_warning(
    validate_signing_config(config, platform = "mac", sign = TRUE),
    "no notarization credentials"
  )
  expect_silent(
    validate_signing_config(mac_signing_config(), platform = "mac", sign = FALSE)
  )
})

test_that("validate_signing_config warns about missing Windows cert", {
  config <- list(signing = list(
    sign = TRUE,
    win = list(certificate_file = NULL)
  ))

  withr::with_envvar(c(CSC_LINK = NA, WIN_CSC_LINK = NA), {
    w <- expect_warning(
      validate_signing_config(config, platform = "win"),
      "unsigned"
    )
  })
  expect_match(conditionMessage(w), "WIN_CSC_LINK")
  expect_match(conditionMessage(w), "(^|[^_])CSC_LINK")
  expect_match(conditionMessage(w), "certificate_file")
})

test_that("validate_signing_config accepts WIN_CSC_LINK or CSC_LINK for Windows", {
  config <- list(signing = list(sign = TRUE))

  withr::local_envvar(
    WIN_CSC_LINK = "/ci/win.pfx", WIN_CSC_KEY_PASSWORD = "secret",
    CSC_LINK = NA, CSC_KEY_PASSWORD = NA
  )
  expect_silent(validate_signing_config(config, platform = "win"))

  withr::local_envvar(
    WIN_CSC_LINK = NA, WIN_CSC_KEY_PASSWORD = NA,
    CSC_LINK = "/ci/win.pfx", CSC_KEY_PASSWORD = "secret"
  )
  expect_silent(validate_signing_config(config, platform = "win"))

  # electron-builder falls back to CSC_KEY_PASSWORD for a WIN_CSC_LINK cert
  withr::local_envvar(
    WIN_CSC_LINK = "/ci/win.pfx", WIN_CSC_KEY_PASSWORD = NA,
    CSC_LINK = NA, CSC_KEY_PASSWORD = "secret"
  )
  expect_silent(validate_signing_config(config, platform = "win"))
})

test_that("validate_signing_config reads the certificate_file password from either variable", {
  config <- list(signing = list(
    sign = TRUE,
    win = list(certificate_file = "certs/signing.pfx")
  ))
  withr::local_envvar(WIN_CSC_LINK = NA, CSC_LINK = NA)

  withr::local_envvar(WIN_CSC_KEY_PASSWORD = "secret", CSC_KEY_PASSWORD = NA)
  expect_silent(validate_signing_config(config, platform = "win"))

  withr::local_envvar(WIN_CSC_KEY_PASSWORD = NA, CSC_KEY_PASSWORD = "secret")
  expect_silent(validate_signing_config(config, platform = "win"))

  withr::local_envvar(WIN_CSC_KEY_PASSWORD = NA, CSC_KEY_PASSWORD = NA)
  w <- expect_warning(
    validate_signing_config(config, platform = "win"),
    "signing may fail"
  )
  expect_match(conditionMessage(w), "WIN_CSC_KEY_PASSWORD")
  expect_match(conditionMessage(w), "(^|[^_])CSC_KEY_PASSWORD")
})

test_that("validate_signing_config stops at an empty Windows variable like electron-builder", {
  # Windows cannot hold an empty environment variable: Sys.setenv(X = "")
  # unsets it there
  skip_on_os("windows")
  config <- list(signing = list(sign = TRUE))

  # An empty WIN_CSC_LINK hides CSC_LINK, so the build is unsigned
  withr::local_envvar(
    WIN_CSC_LINK = "", CSC_LINK = "/ci/win.pfx",
    WIN_CSC_KEY_PASSWORD = NA, CSC_KEY_PASSWORD = "secret"
  )
  w <- expect_warning(
    validate_signing_config(config, platform = "win"),
    "set but empty"
  )
  expect_match(conditionMessage(w), "WIN_CSC_LINK")

  # An empty WIN_CSC_KEY_PASSWORD hides CSC_KEY_PASSWORD
  withr::local_envvar(WIN_CSC_LINK = "/ci/win.pfx", WIN_CSC_KEY_PASSWORD = "")
  w <- expect_warning(
    validate_signing_config(config, platform = "win"),
    "set but empty"
  )
  expect_match(conditionMessage(w), "WIN_CSC_KEY_PASSWORD")
})

test_that("validate_signing_config is silent when sign is FALSE", {
  config <- list(signing = list(sign = FALSE))
  expect_silent(validate_signing_config(config, platform = "mac"))
})

test_that("validate_signing_config is silent with complete macOS config", {
  local_no_tauri_lookup()
  config <- list(signing = list(
    sign = TRUE,
    mac = list(
      identity = "Developer ID Application: Test",
      team_id = "TEAM123",
      notarize = TRUE
    )
  ))

  local_notarization_env(APPLE_ID = "test@example.com",
                         APPLE_APP_SPECIFIC_PASSWORD = "xxxx")
  expect_silent(validate_signing_config(config, platform = "mac"))
})

# --- signing through export() and app_check() ---

local_signing_app <- function(config = NULL, env = parent.frame()) {
  appdir <- withr::local_tempdir(.local_envir = env)
  writeLines("library(shiny)\nshinyApp(fluidPage(), function(input, output) {})",
             fs::path(appdir, "app.R"))
  if (!is.null(config)) {
    yaml::write_yaml(config, fs::path(appdir, "_shinytauri.yml"))
  }
  appdir
}

# Run export() without shinylive or a dependency lookup, on a Mac whose
# cargo-tauri is local_fake_tauri_build()'s.
local_recorded_build <- function(env = parent.frame()) {
  local_mocked_bindings(
    convert_app_to_shinylive = function(appdir, destdir, ...) {
      out <- fs::path(destdir, "shinylive-app")
      fs::dir_create(out)
      writeLines("<html></html>", fs::path(out, "index.html"))
      out
    },
    resolve_app_dependencies = function(...) NULL,
    .env = env
  )
  local_fake_tauri_build(env = env)
}

test_that("export(sign = TRUE) checks credentials without signing.sign in the config", {
  appdir <- local_signing_app(list(signing = list(
    mac = list(identity = "Developer ID Application: Test")
  )))
  local_notarization_env()
  # macOS targets build only on a Mac; this pretends to be one.
  local_recorded_build()

  expect_no_warning(expect_no_error(
    export(appdir, fs::path(withr::local_tempdir(), "out"),
           platform = "mac", arch = "arm64", verbose = FALSE)
  ))
  # Signing is not supported yet, so the build warns and goes on unsigned.
  expect_warning(
    expect_warning(
      expect_no_error(
        export(appdir, fs::path(withr::local_tempdir(), "out"),
               platform = "mac", arch = "arm64", sign = TRUE, verbose = FALSE)
      ),
      class = "shinytauri_sign_not_implemented"
    ),
    "no notarization credentials"
  )
})

test_that("app_check(sign = TRUE) checks credentials without signing.sign in the config", {
  local_no_tauri_lookup()
  local_tauri_toolchain_ok()
  appdir <- local_signing_app(list(signing = list(
    mac = list(identity = "Developer ID Application: Test")
  )))
  local_notarization_env()

  expect_no_warning(app_check(appdir, platform = "mac", verbose = FALSE))
  expect_warning(
    app_check(appdir, platform = "mac", sign = TRUE, verbose = FALSE),
    "no notarization credentials"
  )
})
