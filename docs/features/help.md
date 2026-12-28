# A `--help` listing GEEB's environment variables

**Summary:** document the variables GEEB reads, honestly for the build at hand, from the program itself.

## Motivation

GEEB now reads several variables: log levels, a fixed `dt`, the input script, the frame-time log, and the data, save and capture directories. They're described in [loop.md](../design/loop.md) ("Errors and logging", "Scripted runs", "Debug aids" and "Frame capture") and [files.md](../design/files.md) ("Where the files live"), but nothing at the command line says which exist, and some only exist with a feature.

## Proposal

- **One table** holds each variable's native name, its web query parameter (if any), the feature it needs, and a one-line summary. The code that reads a variable takes its name from that table, so the help can't drift from what's read.
- **`--help` natively:** prints the table and exits before a window opens. A variable whose feature isn't in this build is listed as such, not left out.
- **GEEB's variables only.** Carts keep documenting their own, such as the shadows cart's, in their READMEs.

## Tasks

- [ ] The table, with the logger and the diagnostics modules reading their names from it.
- [ ] `--help` in `geeb_main!`'s entry point.
- [ ] Later: `?help` on web, logging the same table with the query parameters' names.
