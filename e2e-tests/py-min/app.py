# The smallest Python app: shiny only, for the bundled and auto-download
# smoke runs.
from shiny import App, ui

app_ui = ui.page_fluid(ui.h1("py-min"), title="py-min")


def server(input, output, session):
    pass


app = App(app_ui, server)
