library(shiny)

# The app's own page must not be able to call the wrapper's commands or
# load a shell page. The window title reports what
# happened to each command, and the wrapper logs the blocked navigation.
# The outside frame must be allowed where the wrapper sees frames, and the
# outside link must reach the browser.
#
# On Linux the page does not click the link itself: WebKitGTK drops a
# window that a script opens without a click. The smoke test clicks it with
# a real mouse click (`--click-at`) once the title reports the two answers.
# For that the link fills a fixed bar across the top of the page, 120 px
# high, and on Linux the title reports when a click reaches it.
#
# Where the page clicks for itself, macOS and Windows, it also clicks a
# `target="_blank"` link, and a frame sends the whole window to an outside
# address: both must reach the browser, and neither may load in the window.
#
# Under SHINYTAURI_PROBE_DOWNLOAD (smoke's --probe-download) the page also
# has a downloadButton serving report.csv and a downloadLink serving
# link.csv, and clicks the one it names, or with `both` each in turn, once
# Shiny has given it an address. The wrapper logs where each file went.
#
# The page also writes one console error, which the wrapper's log must show
# as `[ERROR] [renderer] ipc-probe console check` on every system.
real_click <- Sys.info()[["sysname"]] == "Linux"
probe_download <- switch(
  Sys.getenv("SHINYTAURI_PROBE_DOWNLOAD"),
  both = c("report", "link"),
  report = "report",
  link = "link"
)

probe <- paste0("
(function () {
  console.error('ipc-probe console check');
  var realClick = ", if (real_click) "true" else "false", ";
  var i = window.__TAURI_INTERNALS__;
  var shell = navigator.userAgent.indexOf('Windows') >= 0
    ? 'http://tauri.localhost/lifecycle.html' : 'tauri://localhost/lifecycle.html';
  var link = document.getElementById('outside-link');
  var blank = document.getElementById('blank-link');
  function tryCall(cmd, args) {
    if (!i || typeof i.invoke !== 'function') return Promise.resolve('no-internals');
    return i.invoke(cmd, args).then(function () { return 'allowed'; },
                                    function () { return 'refused'; });
  }
  if (realClick) {
    link.addEventListener('click', function (event) {
      document.title = 'ipc-probe: link clicked (' +
        (event.isTrusted ? 'trusted' : 'untrusted') + ')';
    });
  }
  Promise.all([tryCall('lifecycle_next', { after: null }),
               tryCall('lifecycle_action', { action: { type: 'retry' } })])
    .then(function (r) {
      document.title = 'ipc-probe: ' + r[0] + ' ' + r[1];
      if (!realClick) {
        link.click();
        blank.click();
      }
      setTimeout(function () { window.location.href = shell; }, 500);
    });
})();
")

# Clicks each download control in turn, once Shiny has given it an address
# and enabled it: the first 2 s after the page starts, past the probe's own
# refused navigation (500 ms after its IPC answers), and the next 2 s after
# that. A navigation the page starts before a download's policy answer comes
# back cancels the download: on macOS two clicks in one moment saved only
# the second file.
download_probe <- paste0("
(function () {
  var ids = [", toString(sprintf("'%s'", probe_download)), "];
  var WAIT = 2000;
  function clickWhenReady(i) {
    if (i >= ids.length) return;
    var control = document.getElementById(ids[i]);
    var timer = setInterval(function () {
      if (!control.getAttribute('href') || control.classList.contains('disabled')) return;
      clearInterval(timer);
      control.click();
      setTimeout(function () { clickWhenReady(i + 1); }, WAIT);
    }, 100);
  }
  setTimeout(function () { clickWhenReady(0); }, WAIT);
})();
")

link_style <- paste(
  "position: fixed; left: 0; top: 0; width: 100%; height: 120px;",
  "display: block; z-index: 1000; line-height: 120px; text-align: center;",
  "background: #fff3c4;"
)

ui <- fluidPage(
  title = "ipc-probe: waiting",
  tags$a(id = "outside-link", href = "https://link.shinytauri.invalid/",
         style = link_style, "outside link"),
  tags$div(style = "height: 140px;"),
  p("IPC probe"),
  tags$iframe(src = "https://frame.shinytauri.invalid/", width = "200", height = "100"),
  if (!real_click) {
    tagList(
      tags$a(id = "blank-link", href = "https://blank.shinytauri.invalid/",
             target = "_blank", "blank link"),
      tags$iframe(
        srcdoc = "<script>top.location.href = 'https://top.shinytauri.invalid/';</script>",
        width = "200", height = "100"
      )
    )
  },
  if (!is.null(probe_download)) {
    tagList(
      downloadButton("report", "report"),
      downloadLink("link", "link"),
      tags$script(HTML(download_probe))
    )
  },
  tags$script(HTML(probe))
)

server <- function(input, output, session) {
  output$report <- downloadHandler(
    filename = "report.csv",
    content = function(file) writeLines(c("probe", "report"), file)
  )
  output$link <- downloadHandler(
    filename = "link.csv",
    content = function(file) writeLines(c("probe", "link"), file)
  )
}

shinyApp(ui, server)
