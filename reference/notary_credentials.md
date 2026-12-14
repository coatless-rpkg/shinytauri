# The credentials for Apple's notary service

Tauri notarizes a signed app whenever it finds complete credentials.
They are an Apple ID (`APPLE_ID`, `APPLE_PASSWORD` or
`APPLE_APP_SPECIFIC_PASSWORD`, and a team ID from `APPLE_TEAM_ID` or
`signing.mac.team_id`), or an App Store Connect API key. shinyelectron
and electron-builder give the key's path in `APPLE_API_KEY` and its ID
in `APPLE_API_KEY_ID`; Tauri reads the ID from `APPLE_API_KEY` and the
path from `APPLE_API_KEY_PATH`. Both ways work here.

## Usage

``` r
notary_credentials(mac, call = rlang::caller_env())
```

## Arguments

- mac:

  List. The `signing.mac` settings.

- call:

  Environment. The call to name in the error.

## Value

Named character vector of Tauri's variables, empty when the app is not
notarized.

## Details

Tauri says only in its output that it skips an app with incomplete
credentials, so this warns. Without a team ID Tauri stops, after it has
compiled the app, so this stops.
