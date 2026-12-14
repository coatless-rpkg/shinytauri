# Code Signing and Distribution

A signature tells the user’s computer who made an app, and that nobody
has changed it since. Without one, macOS blocks an app that was
downloaded and Windows warns about it. This guide says what you need for
each system and how to give it to shinytauri.

Signing works the same for R and Python apps and for every
[strategy](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/runtime-strategies.md).
With `bundled`, the R or Python inside the app is signed too.

![A line from a certificate to the user. The certificate comes from
Apple or an authority, or is your own GnuPG key. export(sign = TRUE)
signs the app with it. On macOS only, Apple then notarizes the app. The
user's system checks the signature when the app
opens.](../reference/figures/signing-chain.svg)![A line from a
certificate to the user. The certificate comes from Apple or an
authority, or is your own GnuPG key. export(sign = TRUE) signs the app
with it. On macOS only, Apple then notarizes the app. The user's system
checks the signature when the app
opens.](../reference/figures/signing-chain-dark.svg)

From a certificate to an app that the user’s system accepts.

## When signing matters

You need no signature to try an app on your own computer, or to give it
to a few people who know how to get past the warning. Sign an app that
you give to the public, or to an organization whose computers refuse
unsigned programs.

|  | macOS | Windows | Linux |
|----|----|----|----|
| **Certificate** | Developer ID Application, from Apple | Code signing certificate, from a certificate authority or a signing service | A GnuPG key that you make yourself |
| **Also needed** | Notarization by Apple | A reputation, which grows with downloads | Nothing |
| **Without it** | The app is blocked until the user allows it | A warning about an unknown publisher | No difference when the app opens |

A signature says who made the app. It is not what lets an installed app
trust an update: [automatic
updates](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/auto-updates.md)
have a key of their own.

## Without a certificate

You can give people the unsigned app. They get past the warning once, as
[Troubleshooting for App
Users](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/troubleshooting-app-users.md)
shows.

[Apptrope](https://apptrope.caffeinatedmath.com) is another way to give
someone a Shiny app, and needs no developer certificate from you. It is
a free desktop app for macOS, Windows and Linux that runs R and Python
apps. You export your app from it as one `.apptrope` file. The other
person opens that file in their copy of Apptrope, which checks that the
file was not changed and installs what the app needs.

|  | shinytauri | Apptrope |
|----|----|----|
| **People install** | Your app | Apptrope, once. Then they open your file in it |
| **They see** | An app with your name and icon, in a window of its own | Your app in a tab of Apptrope |
| **Your certificate** | Needed to avoid the warning | Not needed |
| **Internet at the first start** | Depends on the [strategy](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/runtime-strategies.md) | Needed, for R or Python and the packages |

[Create and share a
bundle](https://apptrope.caffeinatedmath.com/docs/sharing-bundles.html)
has the steps, and the [Apptrope
documentation](https://apptrope.caffeinatedmath.com/docs/index.html) the
rest. Apptrope is still a preview. Its own installer is not signed for
Windows yet, so Windows warns people once, when they install it.

## Turning signing on

Add `sign = TRUE` to
[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md),
or turn it on in `_shinytauri.yml`:

``` r

export("my-app", "build", sign = TRUE)
```

``` yaml
signing:
  sign: true
```

Either one is enough: `sign = FALSE` in the call does not turn off what
the file turns on.

Certificates and passwords come from environment variables and never go
into `_shinytauri.yml`. shinytauri does not write them into the project,
and hides them in what it prints. Without `sign`, it ignores those
variables.

Check the setup before a long build:

``` r

app_check("my-app", sign = TRUE)
```

[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
makes the same checks before it converts anything. On macOS and Windows
it stops when a certificate is missing. It never makes an unsigned app
in place of the signed one that you asked for. For Linux, see
[below](#linux-optional-gpg-signing).

## macOS: sign and notarize

**What you need**

1.  A membership of the [Apple Developer
    Program](https://developer.apple.com/programs/), which has a yearly
    fee.
2.  A **Developer ID Application** certificate, from the Certificates
    page of your developer account. Certificates for the App Store do
    not work here.
3.  Credentials for notarization: an [app-specific
    password](https://support.apple.com/en-us/102654) for your Apple ID,
    or an API key from App Store Connect.
4.  The Xcode Command Line Tools, which hold the signing tools.

**The certificate.** If it is in your keychain, there is nothing to set.
shinytauri uses the one valid Developer ID Application identity that it
finds. When there are several, it stops and lists them, and you name
one:

``` yaml
signing:
  sign: true
  mac:
    identity: "Developer ID Application: Your Name (TEAMID)"
```

To use a certificate file instead, as on a build server, export it from
Keychain Access as a `.p12` file and set two variables:

``` bash
export CSC_LINK="/path/to/certificate.p12"      # or the file as base64 text
export CSC_KEY_PASSWORD="its password"
```

shinytauri puts the certificate into a temporary keychain and removes
that when the build ends. Your own keychain stays as it is.

**Notarization.** Apple checks the app for malware and gives it a
ticket. The app is notarized whenever the credentials are set. With an
Apple ID:

``` bash
export APPLE_ID="you@example.com"
export APPLE_APP_SPECIFIC_PASSWORD="xxxx-xxxx-xxxx-xxxx"
export APPLE_TEAM_ID="XXXXXXXXXX"               # or signing.mac.team_id
```

Or with an API key:

``` bash
export APPLE_API_KEY_ID="XXXXXXXXXX"
export APPLE_API_ISSUER="xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx"
export APPLE_API_KEY_PATH="/path/to/AuthKey_XXXXXXXXXX.p8"
```

Without credentials the app is signed and not notarized, and macOS still
blocks it when it is downloaded. Set `signing.mac.notarize: true` to get
a warning when that happens.

**What a signed app may do.** It runs under Apple’s hardened runtime. It
can use the camera and the microphone, when the user allows it, and
cannot control other apps.

**Without `sign`,** the app gets an ad-hoc signature. It names nobody,
but a Mac needs it to run the app at all. Your own build opens without a
warning, because you did not download it.

## Windows: sign with a code signing certificate

**What you need:** a code signing certificate, or an account with a
signing service, and `signtool.exe` from the Windows SDK.

Since June 2023 the authorities keep the key of a new certificate on a
USB token or in a cloud service, so you may not get a `.pfx` file.
[Microsoft compares the
options](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/code-signing-options)
and their prices.

Set one of these. shinytauri takes the first that it finds:

| Where the certificate is | What to set |
|----|----|
| In the cloud, or anywhere that a program can reach | `signing.win.sign_command`: the command that signs one file, with `%1` for the file |
| In the Windows certificate store, or on a token that puts it there | `signing.win.certificate_thumbprint`: its SHA-1 hash, in quotes |
| In a file | `signing.win.certificate_file`, or the variable `WIN_CSC_LINK` or `CSC_LINK` |

``` yaml
signing:
  sign: true
  win:
    certificate_thumbprint: "0123456789ABCDEF0123456789ABCDEF01234567"
```

The password of a file comes from `WIN_CSC_KEY_PASSWORD` or
`CSC_KEY_PASSWORD`. In PowerShell:

``` powershell
$env:WIN_CSC_LINK = "C:\path\to\certificate.pfx"
$env:WIN_CSC_KEY_PASSWORD = "its password"
```

Tauri’s guide shows [commands for signing
services](https://v2.tauri.app/distribute/sign/windows/), which you can
use for `sign_command`.

The app and its installer are signed, and so are the programs and
libraries of a bundled R or Python that have no signature yet. Each
signature has a timestamp, so it stays valid after the certificate
expires. `signing.win.timestamp_url` sets another timestamp server.

**A signature does not end the warning at once.** SmartScreen also wants
a reputation, which grows as people download your app. Sign every
release with the same identity, so that a new version does not start
from nothing. An EV certificate no longer skips this: Microsoft changed
that in 2024.

## Linux: optional GPG signing

Linux does not check a signature when it opens an AppImage, so most apps
need none. Sign when your users want to check the file themselves:

``` yaml
signing:
  sign: true
  linux:
    gpg_sign: true
```

| File | What to set |
|----|----|
| AppImage | `GPG_KEY`: the ID of a key in your GnuPG keyring. `APPIMAGETOOL_SIGN_PASSPHRASE`: its passphrase |
| `rpm` | `TAURI_SIGNING_RPM_KEY`: the text of the private key. `TAURI_SIGNING_RPM_KEY_PASSPHRASE`: its passphrase |
| `deb` | Nothing: a `deb` cannot be signed, and the build says so |

`gpg --list-secret-keys` shows the keys that you have. Without
`gpg_sign`, `sign = TRUE` changes nothing on Linux.

## Signing in CI

On a build server no certificate lies on a laptop, and every release is
signed the same way. The workflow that comes with shinytauri passes the
certificates for macOS and Windows from the repository’s secrets to
[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md).
Add the secrets, and set `signing.sign: true` in `_shinytauri.yml`:

``` yaml
env:
  CSC_LINK: ${{ runner.os == 'macOS' && secrets.CSC_LINK || '' }}
  CSC_KEY_PASSWORD: ${{ runner.os == 'macOS' && secrets.CSC_KEY_PASSWORD || '' }}
  APPLE_ID: ${{ runner.os == 'macOS' && secrets.APPLE_ID || '' }}
  APPLE_APP_SPECIFIC_PASSWORD: ${{ runner.os == 'macOS' && secrets.APPLE_APP_SPECIFIC_PASSWORD || '' }}
  APPLE_TEAM_ID: ${{ runner.os == 'macOS' && secrets.APPLE_TEAM_ID || '' }}
  WIN_CSC_LINK: ${{ runner.os == 'Windows' && secrets.WIN_CSC_LINK || '' }}
  WIN_CSC_KEY_PASSWORD: ${{ runner.os == 'Windows' && secrets.WIN_CSC_KEY_PASSWORD || '' }}
```

`CSC_LINK` and `WIN_CSC_LINK` hold the certificate file as base64 text,
which `base64 -i certificate.p12` prints on a Mac. See [Building with
GitHub
Actions](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/github-actions.html#signing-in-ci).

## When signing fails

| You see | What to do |
|----|----|
| `Signing a macOS build needs a "Developer ID Application" certificate, and the keychain has none.` | Install the certificate, or set `CSC_LINK` and `CSC_KEY_PASSWORD` |
| `<n> identities in the keychain can sign this build.` | Set `signing.mac.identity` to one of those listed |
| `The certificate in CSC_LINK is not "<name>".` | `signing.mac.identity` names another certificate. Correct it, or leave it out |
| `The certificate in CSC_LINK cannot sign the app.` | Read the reason below it, such as a wrong password |
| `CSC_LINK holds no certificate.` | The value is neither the path of a file nor base64 text. A path starts from the working directory |
| `Notarizing with an Apple ID needs a team ID.` | Set `APPLE_TEAM_ID` or `signing.mac.team_id` |
| `The app will not be notarized: the credentials are not complete.` | A warning. Set the variables that it names |
| `Signing a Windows build needs a certificate.` | Set one of the three in the table above |
| `Signing needs signtool.exe, which was not found.` | Install the Windows SDK, or set `TAURI_WINDOWS_SIGNTOOL_PATH` to the tool |
| `The Windows certificate has no password, so signing fails if it needs one.` | A warning. Set `WIN_CSC_KEY_PASSWORD` if the file has a password |
| `GnuPG has no secret key "<id>", which GPG_KEY names.` | Import the key with `gpg --import` |

When Apple refuses to notarize an app, its answer is in the output of
the build.

## Environment variables reference

A variable that is set but empty counts as not set, as a missing secret
does in GitHub Actions. Where two names are given, the first wins.

| Variable | System | What it holds |
|----|----|----|
| `APPLE_CERTIFICATE`, `CSC_LINK` | macOS | The `.p12` file: a path, or base64 text |
| `APPLE_CERTIFICATE_PASSWORD`, `CSC_KEY_PASSWORD` | macOS | The password that goes with it |
| `APPLE_SIGNING_IDENTITY` | macOS | The identity to sign with; wins over `signing.mac.identity` |
| `APPLE_ID` | macOS | The Apple ID for notarization |
| `APPLE_PASSWORD`, `APPLE_APP_SPECIFIC_PASSWORD` | macOS | Its app-specific password |
| `APPLE_TEAM_ID` | macOS | The team ID; wins over `signing.mac.team_id` |
| `APPLE_API_KEY_ID`, `APPLE_API_ISSUER` | macOS | The ID and the issuer of an API key |
| `APPLE_API_KEY_PATH` | macOS | The key’s `.p8` file. Not needed when `AuthKey_<ID>.p8` is in `~/private_keys`, `~/.private_keys` or `~/.appstoreconnect/private_keys` |
| `WIN_CSC_LINK`, `CSC_LINK` | Windows | The `.pfx` file: a path, or base64 text |
| `WIN_CSC_KEY_PASSWORD`, `CSC_KEY_PASSWORD` | Windows | Its password |
| `TAURI_WINDOWS_SIGNTOOL_PATH` | Windows | The path of `signtool.exe`, when shinytauri does not find it |
| `GPG_KEY`, `APPIMAGETOOL_SIGN_PASSPHRASE` | Linux | The ID of the AppImage’s key, and its passphrase |
| `TAURI_SIGNING_RPM_KEY`, `TAURI_SIGNING_RPM_KEY_PASSPHRASE` | Linux | The text of the `rpm`’s private key, and its passphrase |

## Next steps

- **[Building with GitHub
  Actions](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/github-actions.md)**:
  signed builds for every system.
- **[Automatic
  Updates](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/auto-updates.md)**:
  how installed apps get a new version.
- **[Configuration
  Guide](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/configuration.html#signing)**:
  every key under `signing`.
