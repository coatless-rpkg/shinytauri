# Needs nothing beyond shiny, so the only prompt is the runtime picker.
library(shiny)

ui <- fluidPage(
  title = "picker-r",
  h1("picker-r")
)

server <- function(input, output, session) {}

shinyApp(ui, server)
