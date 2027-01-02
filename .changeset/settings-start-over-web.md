---
"@brink-lang/web": patch
---

A setting removed from `brink.toml` stops applying right away, instead of when the
project is reopened. Deleting `brink.toml` puts every setting back to its default.
What was set with `setLanguageDialect`, `setTypePolicy` and the lint overrides still
wins over the file.
