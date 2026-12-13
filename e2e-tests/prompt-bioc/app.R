# Needs ProtGenerics, a Bioconductor 3.24 package with no compiled code, so
# the first launch chooses the release and installs BiocVersion first.
library(shiny)
library(ProtGenerics)

ui <- fluidPage(
  title = "prompt-bioc",
  h1("prompt-bioc")
)

server <- function(input, output, session) {}

shinyApp(ui, server)
