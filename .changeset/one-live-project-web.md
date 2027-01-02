---
"@brink-lang/web": patch
"@brink-lang/studio": patch
---

The editor now opens a project with the same code as `brink compile` and the
language server, so they agree on its settings and errors. What changes:

- `brink.toml` decides `dialect` and `types`. If `setLanguageDialect` or
  `setTypePolicy` says something else, that is a warning, and nothing compiles until
  the two agree.
- While `brink.toml` is broken, nothing compiles. The errors in the story stay on
  screen and follow the last settings that could be read.
- `.brink` files that use each other need a `brink.toml`. An empty one is enough.
- A `brink.toml` in a sub-folder makes that folder the project, and its `entry` is
  found there.
