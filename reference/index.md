# Package index

## Export & Build

Main functions for exporting Shiny apps as Tauri desktop applications

- [`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
  : Export Shiny Application as Tauri Desktop Application
- [`build_tauri_app()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/build_tauri_app.md)
  : Build a Tauri application
- [`run_tauri_app()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/run_tauri_app.md)
  : Run a Tauri application for testing

## Conversion

Convert Shiny apps to shinylive format

- [`convert_shiny_to_shinylive()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/convert_shiny_to_shinylive.md)
  : Convert Shiny Application to Shinylive
- [`convert_py_to_shinylive()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/convert_py_to_shinylive.md)
  : Convert Python Shiny Application to Shinylive

## Runtime Management

Install and manage R and Python runtimes, and the Rust toolchain

- [`install_r_portable()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/install_r_portable.md)
  : Install a portable R distribution
- [`install_python_standalone()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/install_python_standalone.md)
  : Install a portable Python distribution
- [`install_rust()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/install_rust.md)
  : Install the Rust toolchain
- [`install_tauri_cli()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/install_tauri_cli.md)
  : Install the Tauri CLI

## Configuration

Configure shinytauri projects

- [`init_config()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/init_config.md)
  : Initialize configuration file
- [`show_config()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/show_config.md)
  : Show Effective Configuration
- [`wizard()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/wizard.md)
  : Interactive Configuration Wizard
- [`enable_auto_updates()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/enable_auto_updates.md)
  : Enable Auto-Updates
- [`disable_auto_updates()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/disable_auto_updates.md)
  : Disable Auto-Updates
- [`check_auto_update_status()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/check_auto_update_status.md)
  : Check Auto-Update Status
- [`generate_update_keys()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/generate_update_keys.md)
  : Make the key pair that signs updates
- [`merge_latest_json()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/merge_latest_json.md)
  : Join the update feeds of several builds

## Developer Tools

Pre-flight checks, examples, and diagnostics

- [`app_check()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/app_check.md)
  : Check Shiny Application Readiness for Export
- [`app_dependencies()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/app_dependencies.md)
  : Detect an app's package dependencies
- [`available_examples()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/available_examples.md)
  : List Available Examples
- [`example_app()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/example_app.md)
  : Get Path to an Example Application

## Diagnostics

Check system requirements and troubleshoot issues

- [`sitrep_shinytauri()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/sitrep_shinytauri.md)
  : Complete Situation Report
- [`sitrep_tauri_system()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/sitrep_tauri_system.md)
  : System Requirements Situation Report
- [`sitrep_tauri_dependencies()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/sitrep_tauri_dependencies.md)
  : Dependencies Situation Report
- [`sitrep_tauri_build_tools()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/sitrep_tauri_build_tools.md)
  : Build Tools Situation Report
- [`sitrep_tauri_project()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/sitrep_tauri_project.md)
  : Project Situation Report

## Cache Management

Inspect, manage, and clear cached runtimes and assets

- [`cache_info()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/cache_info.md)
  : Show cached runtime information
- [`cache_dir()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/cache_dir.md)
  : Get or create the cache directory path
- [`cache_remove()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/cache_remove.md)
  : Remove a specific cached runtime version
- [`cache_clear()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/cache_clear.md)
  : Clear the asset cache
