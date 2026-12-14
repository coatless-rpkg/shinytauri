# Give an exported shinylive page the app's name as its title

The window shows the page's title. shinylive gives every page the title
"Shiny App", and the app's own title stays inside the page's frame.

## Usage

``` r
title_shinylive_page(page, title)
```

## Arguments

- page:

  Character. Path to the page, an `index.html`.

- title:

  Character. The app's name.

## Value

`page`, invisibly. A page without shinylive's title stays as it is.
