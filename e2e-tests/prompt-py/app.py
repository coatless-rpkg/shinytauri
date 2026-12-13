# Needs pyjokes, which the smoke machines lack, so the wrapper asks before it
# installs it.
import pyjokes
from shiny import App, ui

app_ui = ui.page_fluid(ui.h1("prompt-py"), ui.p(pyjokes.get_joke()), title="prompt-py")


def server(input, output, session):
    pass


app = App(app_ui, server)
