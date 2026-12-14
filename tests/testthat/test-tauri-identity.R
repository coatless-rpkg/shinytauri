test_that("tauri_product_name removes characters Tauri forbids and warns once", {
  expect_warning(name <- tauri_product_name('Sales: Q4 / "Ops"', "sales"), class = "shinytauri_product_name_changed")
  expect_equal(name, "Sales Q4 “Ops”")
  expect_no_warning(expect_equal(tauri_product_name("Sales Dashboard", "sales"), "Sales Dashboard"))
  expect_warning(expect_equal(tauri_product_name("???", "sales"), "sales"), class = "shinytauri_product_name_changed")
})

test_that("a straight apostrophe in the product name becomes a typographic one", {
  expect_warning(name <- tauri_product_name("Bob's App", "bobs-app"), class = "shinytauri_product_name_changed")
  expect_equal(name, "Bob\u2019s App")
  expect_no_warning(expect_equal(tauri_product_name(name, "bobs-app"), name))
})

test_that("tauri_app_version pads to three parts and rejects the rest", {
  expect_equal(tauri_app_version("1"), "1.0.0")
  expect_equal(tauri_app_version("1.2"), "1.2.0")
  expect_equal(tauri_app_version("1.2.3-beta.1"), "1.2.3-beta.1")
  expect_equal(tauri_app_version("1.2.3-rc.0a+build.01"), "1.2.3-rc.0a+build.01")
  for (bad in c("1.2.3.4", "v1.0", "01.0.0", "", "1.0.0-beta.01", "1.0.0-beta..1", "1.0.0+a..b", "99999999999999999999")) {
    expect_error(tauri_app_version(bad), class = "shinytauri_invalid_app_version")
  }
})

test_that("tauri_identity gives the five identity values", {
  config <- list(app = list(slug = "dash-app", version = "1.2.3"))
  identity <- tauri_identity(config, "Dash App")
  expect_named(identity, c("tauri_version", "app_slug", "identifier", "version", "product_name"))
  expect_equal(identity$tauri_version, SHINYTAURI_DEFAULTS$runtime_versions$tauri)
  expect_equal(identity$app_slug, "dash-app")
  expect_equal(identity$identifier, tauri_identifier(config, "dash-app"))
  expect_equal(identity$version, "1.2.3")
  expect_equal(identity$product_name, tauri_product_name("Dash App", "dash-app"))
})

test_that("the identifier follows installer.app_id or the slug, and Tauri's rule", {
  expect_equal(tauri_identifier(list(), "dash-app"), "com.shinytauri.dash-app")
  expect_equal(tauri_identifier(list(installer = list(app_id = "org.example.dash")), "x"), "org.example.dash")
  for (bad in c("org.example/dash", "com.tauri.dev")) {
    expect_error(tauri_identifier(list(installer = list(app_id = bad)), "x"), class = "shinytauri_invalid_app_id")
  }
})
