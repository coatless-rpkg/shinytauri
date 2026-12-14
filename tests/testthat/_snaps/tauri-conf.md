# the default tauri.conf.json matches the contract

    Code
      cat(readLines(file.path(out, "src-tauri", "tauri.conf.json")), sep = "\n")
    Output
      {
        "$schema": "https://schema.tauri.app/config/2",
        "productName": "Demo App",
        "mainBinaryName": "demo-app",
        "version": "1.0.0",
        "identifier": "com.shinytauri.demo-app",
        "build": {
          "frontendDist": "../ui"
        },
        "app": {
          "windows": [],
          "security": {
            "csp": "default-src 'self'; connect-src ipc: http://ipc.localhost; img-src 'self' data:; style-src 'self' 'unsafe-inline'; script-src 'self'; frame-src 'none'; object-src 'none'",
            "dangerousDisableAssetCspModification": ["style-src"],
            "capabilities": ["shell-pages", "usage-page"]
          }
        },
        "bundle": {
          "active": true,
          "targets": ["app", "dmg"],
          "icon": ["icons/32x32.png", "icons/128x128.png", "icons/128x128@2x.png", "icons/icon.icns", "icons/icon.ico"],
          "resources": {
            "../resources/": "resources/"
          },
          "shortDescription": "demo-app - Shiny Tauri App",
          "macOS": {
            "minimumSystemVersion": "15.0",
            "signingIdentity": "-",
            "hardenedRuntime": false,
            "entitlements": "entitlements.plist"
          },
          "windows": {
            "webviewInstallMode": {
              "type": "downloadBootstrapper",
              "silent": true
            }
          },
          "linux": {
            "appimage": {
              "bundleMediaFramework": false
            }
          }
        }
      }

