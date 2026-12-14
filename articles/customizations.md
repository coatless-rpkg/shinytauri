# Customizations

Three things sit around your Shiny content in a desktop build: a loading
window that fills the gap while the app starts, an optional icon that
lives in the system tray, and a native menu bar with the keyboard
shortcuts users expect. shinytauri sets up sensible defaults for each.
This guide is what to change when the defaults are not enough.

## Lifecycle window

When the user double-clicks your app, the app’s window opens within a
few hundred milliseconds. The runtime behind the Shiny app takes longer
than that to come up, especially the first time. The lifecycle window
fills the gap with feedback, then hands the same window over to the
Shiny app once the runtime is ready.

This applies to every [runtime
strategy](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/runtime-strategies.md).
For native R or Python the runtime is a child process; for shinylive it
is WebR or Pyodide booting in the window; for the container strategy it
is the engine pulling or building the image and starting the container.
Each takes seconds to ready up, and each surfaces its progress through
the same lifecycle window.

It moves through several phases. You configure the first two; the rest
are driven automatically by what the runtime is doing.

![A line from the startup screen, with your logo and name, over the
progress screen to your app, all in the same window. A side track holds
a question if one is needed: install packages, or which R? A branch
leads to the error screen, with Retry and
Quit.](../reference/figures/lifecycle-phases.svg)![A line from the
startup screen, with your logo and name, over the progress screen to
your app, all in the same window. A side track holds a question if one
is needed: install packages, or which R? A branch leads to the error
screen, with Retry and
Quit.](../reference/figures/lifecycle-phases-dark.svg)

The screens of one window, from the start to your app.

| Phase | Shown when | What you control |
|----|----|----|
| Splash | The app is starting up | Logo image, loading text, text colour |
| Preloader | The runtime is downloading or starting | Headline message |
| Dependency confirmation | Missing R or Python packages were found | (automatic UI) |
| Runtime picker | Several R or Python runtimes are installed | (automatic UI) |
| Error | Anything failed during startup | (automatic UI with Retry / Quit) |

### Splash

The first thing the user sees. By default, the app’s name above an
animated pulse bar. The pieces you can change are the loading text, its
colour, an optional logo image, and how long the splash lingers:

![A startup screen with its settings: the logo comes from splash.image,
the name from app.name, the text and its colour from splash.text and
splash.text_color, and the background from
splash.background.](../reference/figures/splash-anatomy.svg)![A startup
screen with its settings: the logo comes from splash.image, the name
from app.name, the text and its colour from splash.text and
splash.text_color, and the background from
splash.background.](../reference/figures/splash-anatomy-dark.svg)

The parts of the startup screen, and the setting for each.

``` yaml
splash:
  text: "Loading dashboard..."
  text_color: "#eaeaea"
  image: "assets/logo.png"
  duration: 1500
  background: "#1a1a2e"
```

| Option | Description | Default |
|----|----|----|
| `enabled` | Show the splash state at all; if `false`, the lifecycle window opens directly to the preloader | `true` |
| `duration` | Minimum display time in milliseconds before transitioning out of the splash | `1500` |
| `text` | Loading text shown under the logo | `"Loading..."` |
| `text_color` | Colour of the loading text (hex or CSS colour) | `"#333333"` |
| `image` | Path to a PNG logo, relative to the app directory; rendered at up to 128 px square. If the file is missing, the build warns and the splash shows the app’s initial | none |
| `background` | Background colour of the lifecycle window during the splash phase (hex or CSS colour) | `null` (inherit from `_brand.yml`) |

If you set `splash.background`, that wins. Otherwise the window inherits
its background colour from
[`_brand.yml > color > background`](https://posit-dev.github.io/brand-yml/),
and falls back to a soft off-white (`#f8fafc`) when no brand file is
present.

If you do not set any splash keys at all, the splash still shows: the
app name comes from `app.name`, and the rest uses defaults. Override
only the keys you care about.

> **Tip**
>
> A PNG with a transparent background sits cleanly on whatever colour
> the lifecycle window happens to use, light or dark.

### Preloader

Once the runtime starts emitting status events (“Starting Shiny server”,
“Downloading R 4.4.1”, and so on), the splash gives way to the
preloader: a headline message, a phase detail line, and a progress bar.
You set the headline and the visual style of the loading indicator; the
phase detail and bar come from the runtime itself.

``` yaml
preloader:
  message: "Starting your dashboard..."
  style: "spinner"
  background: "#0f172a"
```

| Option | Description | Default |
|----|----|----|
| `message` | Headline shown above the phase detail | `"Loading application..."` |
| `style` | Loading indicator: `"spinner"`, `"bar"`, or `"dots"` | `"spinner"` |
| `background` | Background colour during the preloader phase (hex or CSS colour) | `null` (inherit from `_brand.yml`) |

The three styles render differently above the progress bar:

![Three progress screens with the same message, detail line and progress
bar. spinner adds a turning circle above the message, bar adds nothing,
and dots adds three dots after the
message.](../reference/figures/preloader-styles.svg)![Three progress
screens with the same message, detail line and progress bar. spinner
adds a turning circle above the message, bar adds nothing, and dots adds
three dots after the
message.](../reference/figures/preloader-styles-dark.svg)

The three styles of the progress screen.

- **`spinner`** adds a small rotating circle above the message.
- **`bar`** shows only the progress bar; the message and detail sit
  above it.
- **`dots`** appends an animated `.`, `..`, `...` to the message.

When the runtime reports a percent-complete (e.g. during a runtime
download), the progress bar fills accordingly regardless of style.

### Advanced lifecycle options

The `lifecycle` section of `_shinytauri.yml` provides lower-level
controls for the lifecycle window: timeouts, log visibility, custom HTML
overrides, and install or version prompts.

``` yaml
lifecycle:
  show_phase_details: true
  error_show_logs: true
  startup_timeout: 180000
  shutdown_timeout: 10000
  custom_splash_html: null
  custom_error_html: null
  prompt_before_install: false
  prompt_runtime_version: false
```

| Option | Type | Description | Default |
|----|----|----|----|
| `show_phase_details` | boolean | Show the phase-detail line under the preloader headline | `true` |
| `error_show_logs` | boolean | Show the collapsible error-log block in the error state | `true` |
| `startup_timeout` | integer (ms) | Maximum milliseconds to wait for the R, Python, or container server to answer before showing a startup error | `180000` |
| `shutdown_timeout` | integer (ms) | Maximum milliseconds to wait for backend teardown before force-quitting or installing an update | `10000` |
| `custom_splash_html` | string | Raw HTML that replaces the entire splash state; `null` uses the built-in splash | `null` |
| `custom_error_html` | string | Raw HTML that replaces the entire error state; `null` uses the built-in error view | `null` |
| `prompt_before_install` | boolean | Prompt the user before installing missing R or Python packages | `false` |
| `prompt_runtime_version` | boolean | Show a runtime-version picker when multiple R or Python installations are detected. An `auto-download` app with Bioconductor packages always uses the R it downloads, which matches the app’s Bioconductor release | `false` |

`custom_splash_html` and `custom_error_html` replace the full inner
content of the corresponding state `<div>`. Any HTML is accepted; inline
styles are allowed by the lifecycle window’s Content Security Policy.
Leave both `null` to use the branded defaults driven by your other
splash and preloader settings.

## Brand

A `_brand.yml` next to your app sets the colours and font of the shell’s
own screens: the splash, the progress, error and closing screens, and a
suite’s launcher. shinytauri reads four values from it, using the
[brand.yml](https://posit-dev.github.io/brand-yml/) format:

| `_brand.yml` key | Where it shows |
|----|----|
| `color.background` | The page behind every screen |
| `color.foreground` | Titles and text |
| `color.primary` | The logo tile, progress bars, buttons and launcher icons |
| `typography.base` | The font, with the system font after it |

The other colours, such as cards, grey text, tags, borders and the
progress track, are blended from the background and the foreground. A
dark brand gets light text on slightly lighter cards, and a light brand
the reverse. Text on the primary colour is white or near-black,
whichever reads better, and error and warning messages keep a red or
amber tint that stays readable on both.

``` yaml
# _brand.yml
color:
  background: "#222222"
  foreground: "#ffffff"
  primary: "#375a7f"
typography:
  base: Lato
```

Colours are hex values, such as `"#375a7f"`, or colour names, such as
`darkslategray`. A key can also name a colour from `color.palette`.
Anything else is ignored, so a `_brand.yml` cannot change the screens’
layout.

![A dark launcher with the brand values it uses: typography.base.family
for the font, color.foreground for the text, color.primary for the app
icons and color.background for the
window.](../reference/figures/brand-roles.svg)![A dark launcher with the
brand values it uses: typography.base.family for the font,
color.foreground for the text, color.primary for the app icons and
color.background for the
window.](../reference/figures/brand-roles-dark.svg)

Which value of `_brand.yml` goes where, on the launcher of a suite.

### Bootswatch themes

If your app uses a Bootswatch theme through bslib, name it in
`_brand.yml` where bslib reads it, and the shell’s screens follow it
too:

``` yaml
# _brand.yml
defaults:
  shiny:
    theme:
      preset: darkly
```

shinytauri reads the theme’s colours and font from bslib when you
export, so bslib must be installed on the machine that builds the app.
Colours set under `color` win over the theme’s. If bslib is not
installed, or does not know the name, the export says so and leaves the
theme out, so the screens use the colours under `color`, or the default
colours when there are none.

### Which setting wins

1.  `splash.background`, `splash.text_color` and `preloader.background`
    in `_shinytauri.yml`.
2.  The colours and font in `_brand.yml`.
3.  The Bootswatch theme named in `_brand.yml`.
4.  The default light colours.

With a brand and no `splash.text_color`, the splash’s loading text uses
the brand’s grey text. When the brand’s text would not read on
`splash.background` or `preloader.background`, those screens use white
or dark text instead. A value that is not a CSS colour is left out with
a warning. Without a `_brand.yml`, every screen keeps its default
colours.

> **Note**
>
> The shell does not download fonts. Name a font installed on your
> users’ computers; where it is missing, the system font shows instead.

These settings style the shell’s screens. Your app’s own pages are
styled by Shiny’s theming, not by shinytauri, and it needs a package
that shinytauri does not add on its own. In R, bslib reads `_brand.yml`
only when the brand.yml package is installed with the app: load it in
the app with
[`library(brand.yml)`](https://posit-dev.github.io/brand-yml/pkg/r/) so
that it is found as a dependency. In Python, `ui.Theme.from_brand()`
needs `shiny[theme]` in `requirements.txt`.

## System tray

The system tray (the menu bar on macOS, the system tray on Windows, the
system area on Linux) lets your app live between window appearances. An
icon sits in the tray, a click brings the window back, and the runtime
keeps going whether the window is open or not.

Reach for it when:

- A background process should keep running while the window is hidden.
  The app goes on working, and using battery, while its window is
  hidden.
- Users expect the app to stay reachable from the OS chrome rather than
  the dock.
- You want a one-click reopen path without keeping the window visible.

![A menu bar with the app's tray icon, which comes from tray.icon or is
the app's icon. Its tooltip shows the app's name and status. Its menu,
opened with a right click on Windows, has the status, Show and
Quit.](../reference/figures/tray-anatomy.svg)![A menu bar with the app's
tray icon, which comes from tray.icon or is the app's icon. Its tooltip
shows the app's name and status. Its menu, opened with a right click on
Windows, has the status, Show and
Quit.](../reference/figures/tray-anatomy-dark.svg)

The tray icon, its tooltip and its menu.

The simplest configuration enables the tray and inherits everything
else:

``` yaml
tray:
  enabled: true
```

On Linux, an app with a tray needs libayatana-appindicator3 or
libappindicator3, and building one needs the matching development
package.

Everything else defaults sensibly: the icon comes from the top-level
`icon` key when that is a PNG, the tooltip from `app.name`, and the
buttons behave as users expect. To override:

``` yaml
tray:
  enabled: true
  minimize_to_tray: true   # Minimize button hides to tray
  close_to_tray: false     # Close button still quits
  tooltip: "My Dashboard"  # Hover text on the icon
  icon: "tray-icon.png"    # Custom tray icon (optional)
```

| Option | Description | Default |
|----|----|----|
| `enabled` | Turn on the tray icon | `false` |
| `minimize_to_tray` | Minimize button hides the window to the tray | `true` |
| `close_to_tray` | Close button hides to the tray instead of quitting | `false` |
| `tooltip` | Text shown when the user hovers the icon, until the app reports its first status. After that the tooltip reads `<name> - <status>`, such as `My Dashboard - Running` | App name |
| `icon` | Path to a PNG tray icon, relative to the app directory. If the file is missing, the build warns and uses the app icon | App icon |

### What the buttons do

The two toggles route the window’s minimize and close buttons:

![Where the window's buttons lead. Minimize goes to the tray with
minimize_to_tray: true, the default, and to the taskbar or Dock with
false. Close goes to the tray with close_to_tray: true, and quits the
app with false, the default. In the tray the app goes on
running.](../reference/figures/tray-buttons.svg)![Where the window's
buttons lead. Minimize goes to the tray with minimize_to_tray: true, the
default, and to the taskbar or Dock with false. Close goes to the tray
with close_to_tray: true, and quits the app with false, the default. In
the tray the app goes on
running.](../reference/figures/tray-buttons-dark.svg)

Where the window goes when people minimize or close it.

| `minimize_to_tray` | `close_to_tray` | Minimize button | Close button |
|--------------------|-----------------|-----------------|--------------|
| `true`             | `false`         | Hide to tray    | Quit         |
| `true`             | `true`          | Hide to tray    | Hide to tray |
| `false`            | `true`          | Minimize        | Hide to tray |

### Tray menu

Clicking the tray icon opens a built-in menu: a left click on macOS and
Linux, and a right click on Windows. On Windows, a double click on the
icon brings the window forward. The menu has three entries:

- **Status: …**, a greyed-out line that says what the app is doing, such
  as Starting… or Running.
- **Show** brings the window forward.
- **Quit** exits the app.

### Tray icon, per platform

| Platform | Format | Recommended size |
|----------|--------|------------------|
| macOS    | PNG    | 16×16 or 32×32   |
| Windows  | PNG    | 16×16 to 256×256 |
| Linux    | PNG    | 16×16 to 512×512 |

> **Note**
>
> The default icon, a window outline, is a *template* image on macOS:
> the menu bar draws it in the colour of its text, for light and dark
> mode. An icon you supply is shown as it is, in its own colours.

The tray reads PNG files only, on every platform. So when the app icon
is an `.icns` or an `.ico` file, set `tray.icon` to a PNG. Otherwise
[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
warns, and the tray shows a built-in icon, a small window outline. The
tray also shows this icon when neither `tray.icon` nor an app icon is
set, and when the PNG cannot be read at run time.

## Application menu

Users expect File, Edit, View, and Help menus and the keyboard shortcuts
their OS provides. A Tauri window has none of these on its own.
shinytauri generates them for you and follows each platform’s
conventions.

The default template is on automatically, so the simplest configuration
is no configuration. To switch to the minimal template, or wire a
documentation URL, set only the keys you need:

``` yaml
menu:
  template: "minimal"
  help_url: "https://docs.example.com"
```

The full set of options:

``` yaml
menu:
  enabled: true
  template: "default"        # "default" or "minimal"
  show_dev_tools: false      # Adds "Toggle Developer Tools" to View
  help_url: "https://docs.example.com"
```

| Option | Description | Default |
|----|----|----|
| `enabled` | Build a native application menu | `true` |
| `template` | `"default"` (full menu) or `"minimal"` (essentials only) | `"default"` |
| `show_dev_tools` | Add a DevTools toggle to the View menu | `false` |
| `help_url` | `http://`, `https://` or `mailto:` address opened by Help → Documentation | none |

Turning the menu off with `menu.enabled: false` also removes Help \>
Resource Usage, which is the only way to open that window, and Help \>
View Logs. On macOS the app keeps its app-name menu (About, Hide, Quit)
and an Edit menu so that Cmd+Q, Cmd+C and Cmd+V keep working. On Windows
and Linux the window has no menu bar. A suite keeps its Apps menu either
way.

### What each template includes

![Two lines past the menus App, File, Edit, View, Window and Help. The
default template stops at all of them. The minimal template passes View
and Window without a stop, and its Edit menu has only copy and paste
commands. The App menu exists only on
macOS.](../reference/figures/menu-templates.svg)![Two lines past the
menus App, File, Edit, View, Window and Help. The default template stops
at all of them. The minimal template passes View and Window without a
stop, and its Edit menu has only copy and paste commands. The App menu
exists only on macOS.](../reference/figures/menu-templates-dark.svg)

The menus of the two templates.

**`default`** is the full application menu:

- **App** (macOS only) About, Services, Hide, Hide Others, Show All,
  Quit
- **File** Close Window (macOS) / Exit (Windows) / Quit (Linux)
- **Edit** Undo, Redo, Cut, Copy, Paste, Select All
- **View** Reload, Force Reload (the same action as Reload), Toggle
  Developer Tools (only with `show_dev_tools`), Actual Size, Zoom In,
  Zoom Out, Toggle Full Screen
- **Window** Minimize, Zoom, and on macOS Bring All to Front; on Windows
  and Linux also Close
- **Apps** (suites only) Back to Launcher
- **Help** Documentation (when `help_url` is set), View Logs, Resource
  Usage, Check for Updates… (when updates are on), About

**`minimal`** drops View and Window, and trims Edit to clipboard verbs:

- **App** (macOS only) About, Quit
- **File** Close Window (macOS) / Exit (Windows) / Quit (Linux)
- **Edit** Cut, Copy, Paste, Select All
- **Apps** (suites only) Back to Launcher
- **Help** Documentation (when `help_url` is set), View Logs, Resource
  Usage, Check for Updates… (when updates are on), About

### Platform conventions

macOS, Windows, and Linux disagree about where Quit lives. The generated
menu honors each one rather than picking a single layout and forcing it
everywhere.

| Platform | App-name menu? | Quit menu item | Keyboard shortcut |
|----|----|----|----|
| macOS | Yes (About, Services, Hide, Quit) | App-name menu | Cmd+Q |
| Windows | No | File menu, named Exit | (none bound) |
| Linux | No | File menu | Ctrl+Q |

On Windows, Alt+F4 is an OS-level shortcut that closes the active
window. That is distinct from the menu’s Exit item. With `close_to_tray`
on, closing the window, Alt+F4 included, hides it to the tray instead.

### About dialog

Help \> About shows the app name and version, plus whatever metadata you
set under `app`: the description, the author’s name, and the copyright
notice.

``` yaml
app:
  name: "Sales Dashboard"
  slug: "sales-dashboard"
  description: "Quarterly sales explorer"
  author: "Jane Doe <jane@example.org>"
  homepage: "https://example.org/sales"
  copyright: "Copyright 2026 Example Inc."
```

Buttons appear for the settings that apply:

| Button        | Shown when                             |
|---------------|----------------------------------------|
| OK            | Always                                 |
| Visit Website | `app.homepage` is set                  |
| Email         | `app.author` includes an email address |

With `updates.enabled` on, Help also holds **Check for Updates…** on
every system. It answers in a dialog: the app is up to date, a newer
version is ready to download (or already downloading when
`updates.auto_download` is on), or the check failed, with the reason.

The dialog also says the app is built with shinytauri. On macOS, the App
menu’s About item opens the system About panel instead, and it shows the
same name, version, copyright, and credits. The [Configuration
Guide](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/configuration.md)
describes each `app` key.

### DevTools

Set `menu.show_dev_tools: true` during development to build the app with
developer tools and add **View → Toggle Developer Tools**. Users open it
with Cmd+Option+I (macOS) or Ctrl+Shift+I (Windows, Linux). With
`show_dev_tools` off, the app has no developer tools at all. Leave it
off in production builds: DevTools lets anyone in the page inspect and
execute JavaScript, which is exactly what you do not want a released app
to allow. See [Security
Considerations](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/security.md)
for the longer version.

While iterating on the lifecycle window itself,
[`run_tauri_app()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/run_tauri_app.md)
builds the exported project with developer tools and opens them as soon
as the window is ready (`open_devtools = TRUE`, the default), regardless
of `menu.show_dev_tools`. Useful when the lifecycle splash flashes by
too quickly to inspect the menu first. An installed app never opens them
by itself.

## Wiring it all together

A complete config that uses all three knobs at once. Drop this into
`_shinytauri.yml` and adjust to taste:

``` yaml
app:
  name: "My Dashboard"
  slug: "my-dashboard"
  version: "1.0.0"

splash:
  text: "Loading dashboard..."
  image: "assets/logo.png"
  background: "#1a1a2e"
  text_color: "#eaeaea"
  duration: 2000

preloader:
  message: "Starting your dashboard..."
  style: "spinner"

tray:
  enabled: true
  close_to_tray: true
  tooltip: "My Dashboard"

menu:
  template: "minimal"
  help_url: "https://docs.example.com/my-dashboard"
```

That gives you a dark branded splash that lingers for two seconds, a
spinner during runtime startup, a tray icon that holds onto the app when
the user closes the window, and a short menu bar (File, Edit and Help,
with an app-name menu first on macOS) with a Help \> Documentation entry
pointing at your docs. Every other key uses its default.

## Editing config from R

`_shinytauri.yml` is just a YAML file. To edit it from R, read it with
[`yaml::read_yaml()`](https://yaml.r-lib.org/reference/read_yaml.html),
mutate the list, and write it back:

``` r

config_path <- file.path("path/to/app", "_shinytauri.yml")
config <- yaml::read_yaml(config_path)

config$tray$enabled <- TRUE
config$tray$close_to_tray <- TRUE
config$splash$text <- "Loading dashboard..."

yaml::write_yaml(config, config_path)
```

To inspect the effective configuration (your file deep-merged with the
defaults and validated), call the exported `show_config("path/to/app")`.

Useful for project setup scripts, CI templating, or any case where you
want the configuration to live alongside the code that depends on it.

## Next steps

- **[Configuration](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/configuration.md)**
  for the full `_shinytauri.yml` reference.
- **[Auto
  Updates](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/auto-updates.md)**
  to keep installed apps current.
- **[Security
  Considerations](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/security.md)**
  for the rules around DevTools and released builds.
- **[Troubleshooting](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/troubleshooting.md)**
  when something is not behaving the way the docs say it should.
