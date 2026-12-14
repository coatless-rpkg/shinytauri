# the generated project grants the two commands to the shell pages only

    Code
      cat(readLines(file.path(out, "src-tauri", "capabilities", "shell-pages.json")),
      sep = "\n")
    Output
      {
        "identifier": "shell-pages",
        "description": "The bundled shell pages in the main window may call the two lifecycle commands",
        "local": true,
        "windows": ["main"],
        "permissions": ["allow-lifecycle-action", "allow-lifecycle-next"]
      }

# shinytauri.json carries the backend settings

    Code
      cat(readLines(path), sep = "\n")
    Output
      {
        "app_name": "Demo App",
        "app_slug": "demo-app",
        "app_version": "1.0.0",
        "backend": "native-r",
        "backend_config": {
          "runtime_strategy": "system",
          "app_type": "r-shiny",
          "app_slug": "demo-app",
          "prompt_before_install": false,
          "prompt_runtime_version": false,
          "startup_timeout": 180000
        },
        "server_port": 3838,
        "window": {
          "width": 1200,
          "height": 800
        },
        "shutdown_timeout": 10000,
        "log_level": "info",
        "log_dir": "",
        "menu": {
          "enabled": true,
          "template": "default",
          "show_dev_tools": false
        },
        "tray": {
          "enabled": false,
          "minimize_to_tray": true,
          "close_to_tray": false,
          "tooltip": "Demo App"
        }
      }

