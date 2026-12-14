# Temporary: how many calls may surround a ggplot2 plot in this webview.
library(shiny)
library(ggplot2)
nested <- function(depth, code) {
  if (depth == 0) code() else do.call(nested, list(depth - 1, code))
}
draw <- function() {
  file <- tempfile(fileext = ".png")
  png(file)
  print(ggplot(mtcars, aes(wt, mpg, colour = factor(cyl))) + geom_point() + geom_smooth(method = "lm") + facet_wrap(~gear))
  dev.off()
  stopifnot(file.size(file) > 1000)
}
steps <- rbind(data.frame(what = "calls", depth = seq(0, 200, by = 10)),
               data.frame(what = "ggplot2", depth = c(0, 5, 10, 20, 30, 40, 60, 80, 100)))
ui <- fluidPage(tags$script(HTML(
  "Shiny.addCustomMessageHandler('step', s => window.top.console.warn('STEP ' + s));"
)))
server <- function(input, output, session) {
  i <- 0
  observe({
    i <<- i + 1
    if (i > nrow(steps)) return(session$sendCustomMessage("step", "all done"))
    invalidateLater(50)
    step <- steps[i, ]
    said <- tryCatch({
      suppressWarnings(nested(step$depth, if (step$what == "calls") function() 1 else draw))
      "ok"
    }, error = function(e) substr(conditionMessage(e), 1, 60))
    session$sendCustomMessage("step", paste(step$what, step$depth, said))
  })
}
shinyApp(ui, server)
