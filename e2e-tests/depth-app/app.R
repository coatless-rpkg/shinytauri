# Temporary: how deep R's calls can nest in this webview.
library(shiny)
nested <- function(depth, code) {
  if (depth == 0) code() else do.call(nested, list(depth - 1, code))
}
depths <- seq(0, 400, by = 10)
ui <- fluidPage(
  tags$script(HTML("
    const b = new Uint8Array([0,97,115,109,1,0,0,0,1,6,1,96,1,127,1,127,3,2,1,0,7,5,1,1,102,0,0,10,22,1,20,0,32,0,4,127,32,0,65,1,107,16,0,65,1,106,5,65,0,11,11]);
    const src = 'const b = new Uint8Array([' + b.join(',') + ']); WebAssembly.instantiate(b).then(r => { const m = r.instance.exports.f; let lo = 10, hi = 1e6; while (hi - lo > 5) { const x = (lo + hi) >> 1; try { m(x); lo = x; } catch (e) { hi = x; } } postMessage(lo); });';
    const w = new Worker(URL.createObjectURL(new Blob([src], { type: 'text/javascript' })));
    w.onmessage = e => window.top.console.warn('worker wasm depth ' + e.data);
    $(document).on('shiny:value', e => { if (e.name === 'd') window.top.console.warn('R depth ' + e.value); });
  ")),
  textOutput("d")
)
server <- function(input, output, session) {
  i <- reactiveVal(1)
  output$d <- renderText({
    n <- depths[i()]
    nested(n, function() 1)
    if (i() < length(depths)) { invalidateLater(100); isolate(i(i() + 1)) }
    n
  })
}
shinyApp(ui, server)
