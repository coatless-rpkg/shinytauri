# A small R app that needs only shiny.
library(shiny)

ui <- fluidPage(
  title = "r-min",
  h1("r-min"),
  textOutput("version")
)

server <- function(input, output, session) {
  output$version <- renderText(R.version.string)
}

shinyApp(ui, server)
