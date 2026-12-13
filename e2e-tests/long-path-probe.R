want <- commandArgs(TRUE)[1]
base <- file.path(Sys.getenv("RUNNER_TEMP"), "lp")
long <- file.path(base, strrep("a", 100), strrep("b", 100), strrep("c", 60))
made <- dir.create(long, recursive = TRUE, showWarnings = FALSE) &&
  file.create(file.path(long, "f.txt"))
unlink(base, recursive = TRUE)
cat(sprintf("A %d-character path was %s\n", nchar(long) + 6L,
            if (made) "created" else "refused"))
if (made != identical(want, "expect-created")) quit(status = 1L)
