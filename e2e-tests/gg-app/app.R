# Temporary: a common ggplot2 plot.
library(shiny)
library(ggplot2)
ui <- fluidPage(
  tags$script(HTML("$(document).on('shiny:value', e => { if (e.name === 'plot' && e.value && e.value.src) window.top.console.warn('plot shown'); });")),
  plotOutput("plot")
)
server <- function(input, output) {
  output$plot <- renderPlot(ggplot(mtcars, aes(wt, mpg, colour = factor(cyl))) + geom_point() + geom_smooth(method = "lm") + facet_wrap(~gear))
}
shinyApp(ui, server)
