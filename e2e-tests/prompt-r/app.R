# Needs rematch, which the smoke machines lack, so the wrapper asks before
# it installs it.
library(shiny)
library(rematch)

ui <- fluidPage(
  title = "prompt-r",
  h1("prompt-r")
)

server <- function(input, output, session) {}

shinyApp(ui, server)
