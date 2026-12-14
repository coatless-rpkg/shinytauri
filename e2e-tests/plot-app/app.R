# Draws a plot from inside many nested calls, as ggplot2 does, and says so on
# the console once the picture is there. A webview that gives R too little
# stack never gets that far. The console is the top page's, the one the app
# logs: shinylive shows the app in a frame. Where R runs on the page's thread,
# it has a hidden frame beside that one, so the number of frames tells.
library(shiny)

nested <- function(depth, code) {
  if (depth == 0) code() else do.call(nested, list(depth - 1, code))
}

ui <- fluidPage(
  title = "Plot check",
  tags$script(HTML("
    $(document).on('shiny:value', function (event) {
      if (event.name === 'plot' && event.value && event.value.src) {
        window.top.console.warn('the page has ' + window.top.length + ' frames');
        window.top.console.warn('plot shown');
      }
    });
  ")),
  plotOutput("plot")
)

server <- function(input, output) {
  output$plot <- renderPlot(nested(25, function() plot(1:10)))
}

shinyApp(ui, server)
