# Troubleshooting for App Users

Someone gave you an app that was made with shinytauri, and it does not
open or it stopped. This page helps you to get it going again, or to
tell the developer what they need to know. You do not need to know R or
Python.

If you make apps yourself, read the [Troubleshooting
Guide](https://r-pkg.thecoatlessprofessor.com/shinytauri/articles/troubleshooting.md).

| What happened | Where to look |
|----|----|
| macOS or Windows does not let you open the app | [Your computer blocked the app](#your-computer-blocked-the-app) |
| The app shows an error | [The error screen](#the-error-screen) |
| The app asks you something at the start | [Questions at the start](#questions-at-the-start) |
| The app offers an update | [Updates](#updates) |
| Something else is odd | [Other things you might notice](#other-things-you-might-notice) |

## Your computer blocked the app

macOS and Windows warn about a downloaded app when they do not know who
made it. This does not mean that the app is harmful. It does mean that
nobody checked it for you, so go on only if you trust the person who
gave it to you.

![How to open an app that is not signed. macOS says that Apple could not
verify the app: click Done, then in System Settings, under Privacy and
Security, click Open Anyway. Windows says Windows protected your PC:
click More info, check the name of the app, and click Run
anyway.](../reference/figures/os-block-dialogs.svg)![How to open an app
that is not signed. macOS says that Apple could not verify the app:
click Done, then in System Settings, under Privacy and Security, click
Open Anyway. Windows says Windows protected your PC: click More info,
check the name of the app, and click Run
anyway.](../reference/figures/os-block-dialogs-dark.svg)

The way past the warning for an app that is not signed.

### macOS

The app needs macOS 15 or newer. Move it out of the disk image into your
Applications folder first.

1.  Open the app. macOS says that Apple could not verify it. Click
    **Done**.
2.  Open **System Settings \> Privacy & Security** and scroll down to
    **Security**.
3.  Click **Open Anyway**, or first **Open** where that is the button,
    and confirm with your password. The button is there for about an
    hour after step 1.

You do this once for each app.

If macOS says that the app is damaged, or there is no such button,
remove the mark that macOS puts on downloads. Open Terminal and type
this, with the name of your app:

``` bash
xattr -dr com.apple.quarantine "/Applications/My App.app"
```

### Windows

1.  In the window **Windows protected your PC**, click **More info**.
2.  Check that the name is the one that you expect. **Unknown
    publisher** means that the app is not signed.
3.  Click **Run anyway**.

On a computer that belongs to an organization, these buttons can be
missing. Ask your IT team.

## The error screen

When an app cannot start, or stops, it shows this screen.

![The error screen of an app. At the top what went wrong, here
Application crashed, with the message R process exited unexpectedly
(code 1). Show details opens what R or Python said last, here that there
is no package called DT: send that to the developer. Below are two
buttons: Retry, which starts the app again, and
Quit.](../reference/figures/error-screen-anatomy.svg)![The error screen
of an app. At the top what went wrong, here Application crashed, with
the message R process exited unexpectedly (code 1). Show details opens
what R or Python said last, here that there is no package called DT:
send that to the developer. Below are two buttons: Retry, which starts
the app again, and
Quit.](../reference/figures/error-screen-anatomy-dark.svg)

The error screen, and what each part is for.

Click **Retry** first. It starts the app again, and many problems are
gone then, such as a network that was away for a moment.

If the error comes back, look at the title. It tells you how far the app
got.

![What an app does when it opens, and the title of the error screen if a
step fails. Find R, Python or the container, or download it: Failed to
start. Install packages, in some apps: Package installation failed.
Start the app: Application crashed. Wait for it, 3 minutes at most:
Failed to start. Show it: The window stopped
unexpectedly.](../reference/figures/app-startup-steps.svg)![What an app
does when it opens, and the title of the error screen if a step fails.
Find R, Python or the container, or download it: Failed to start.
Install packages, in some apps: Package installation failed. Start the
app: Application crashed. Wait for it, 3 minutes at most: Failed to
start. Show it: The window stopped
unexpectedly.](../reference/figures/app-startup-steps-dark.svg)

The steps of a start. The title of the error screen tells you how far
the app got.

Some apps have an error screen of their own design, which looks
different.

### Failed to start

The app could not get R, Python or its container to run. The message
says why.

| The message says | What to do |
|----|----|
| `This app needs to download R on first launch but no internet connection was detected.` | Connect to the internet and click Retry. Later starts need no network for this |
| `Failed to set up R runtime: <reason>` | Check the network and the free space on your disk, and click Retry. On a work network, ask your IT team |
| `Download integrity check failed.` | The file that arrived is not the one that the developer named. Try again on another network. If it happens there too, tell the developer |
| `This app requires R 4.4.0 or newer, but the R found on your system is <version>.` | Install the current R from <https://www.r-project.org>, and open the app again |
| `Failed to start Rscript: <reason>` | R is not on your computer, or the app did not find it. Install it from <https://www.r-project.org> |
| `R Shiny server failed to start within 180 seconds.` | Your computer may be busy. Click Retry. If it happens again, tell the developer |
| `R exited before the Shiny server was ready.` | Tell the developer |

Apps that use Python say Python in place of R. They need Python 3.9.0 or
newer, from <https://www.python.org>.

Some apps run in a container, which needs the program Docker or Podman:

| The message says | What to do |
|----|----|
| `Docker was not found.`, or `Neither Docker nor Podman was found.` | Install [Docker Desktop](https://docs.docker.com/get-started/get-docker/) or [Podman](https://podman.io/getting-started/installation), start it, and click Retry |
| `Cannot connect to Docker.` | Docker is installed but does not run. Start Docker Desktop and click Retry |
| `Cannot connect to Podman.` | Type `podman machine start` in a terminal, and click Retry |
| `The container image could not be pulled.` or `could not be built.` | The app gets a large file at its first start. Connect to the internet, check the free space on your disk, and click Retry |
| `The container stopped before the Shiny server was ready` | Tell the developer, with the text under Show details |

### Application crashed

The app’s R or Python stopped with an error, either at the start or
while you used the app. What you had typed into the app and not saved is
lost.

    R process exited unexpectedly (code 1)
    R process exited unexpectedly (signal SIGKILL)

Click **Retry**. The app starts anew. If it stops again at the same
point, send the developer the text under **Show details** and what you
did just before. `SIGKILL` often means that the computer ran out of
memory: close other programs and try again.

### Package installation failed

Some apps install what they need at the first start.

- **No internet, or a work network that blocks the download.** Connect,
  or ask your IT team, and click Retry.
- **`this app cannot write to the folder`.** The app may not change the
  folder that was chosen for its packages, and it remembers that choice.
  To be asked again, quit the app and delete the file `preferences.json`
  in the folder `.shinytauri/apps/<name of the app>` in your home
  folder.
- **A missing system library, on Linux.** Run the command that the
  [Packages Required](#packages-required) screen showed, and click
  Retry.
- **`Bioconductor has no release for R <version>`.** Your R is not one
  that Bioconductor supports, often because it is too new. Install the
  current release from <https://www.r-project.org>.

For any other reason, send the message to the developer.

### The window stopped unexpectedly

The part of the app that draws the window stopped, for example because
the page needed too much memory. Click **Retry**. Usually the app is
still running behind it, and you are back where the page starts.

If it happens often, tell the developer what was on the page.

## Questions at the start

### Packages Required

The app lists packages that it needs and that your computer lacks, and
asks where to put them.

| Choice | When to take it |
|----|----|
| **System library (R default)** | You use R yourself, and want the packages there too |
| **App-local library** | You do not use R, or you want to keep your own R as it is. Only this app uses that folder |
| **Custom path…** | Someone told you which folder to use |

An app that uses Python shows the same three choices. There, take the
first one, whatever its name says: it is an environment that only this
app uses.

Click **Install**. With **Skip**, the app starts without them, and may
stop with an error.

On Linux, the screen may show a command that starts with `sudo`. Run it
in a terminal before you click Install. It asks for an administrator’s
password.

### Select Runtime Version

Your computer has more than one R or Python. If you do not know which to
take, choose the highest version, and click **Use Selected**. The app
remembers it.

## Updates

Some apps look for a newer version when they start. **Download** gets it
while you go on working, and **Restart** installs it. Finish your work
before you restart, since the app closes. **Later** asks you again
another time.

**Your computer may ask for an administrator’s password.** That is
normal for an app that was installed for all users, and for a Mac where
you may not change the Applications folder. If you do not have the
password, ask the person who looks after your computer.

**`Updates work only in the installed app`.** On a Mac, you opened the
app inside its disk image. Move it to your Applications folder and open
it there.

**`The update could not be installed.`** You can go on with the version
that you have. Try again later, or download the new version from where
you got the app.

## Other things you might notice

### The app does not open a second time

An app runs once for each user. Opening it again shows the window that
is open already.

### The first start is slow

Some apps download R or Python, install packages, or prepare a container
at their first start. The screen shows what they do. Later starts are
faster.

Apps that run entirely in their window need some seconds at every start.

### The app feels slow

Open **Help \> Resource Usage**. It shows how busy the app is. 100 % is
one full processor core, so more than 100 % is possible.

- **App window** is busy: the page shows a lot at once, such as a long
  table.
- **R server**, **Python server** or **Container** is busy: the app is
  calculating. Wait until it is done.
- The memory goes up and up: quit the app and open it again, and tell
  the developer.

Some apps have no server row, because everything runs in the window.

### A link opens in the browser, or not at all

Links to websites open in your browser, and mail addresses in your mail
program. An app opens no other kinds of links, such as telephone
numbers. Copy the number instead.

### A file that I saved is nowhere

Downloads go into your **Downloads** folder.

### The app does not open on an older Mac

It needs macOS 15 or newer.

## What to send the developer

1.  The title and the message of the error screen.
2.  The text under **Show details**. Select it and copy it.
3.  The newest log file. **Help \> View Logs** opens the folder.
4.  The version of the app, from **Help \> About**, and the version of
    your macOS, Windows or Linux.
5.  What you did just before it happened.

Look through the log before you send it. It can hold the names of your
folders.
