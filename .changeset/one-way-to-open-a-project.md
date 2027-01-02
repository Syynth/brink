---
"@brink-lang/web": patch
---

`compile` and `compileFragment` open a project the way `brink compile` does.

- `.brink` files are one project only if there is a `brink.toml` with them, which can be empty. Without one, the main file is a story by itself, and importing another file is an error that says to add a `brink.toml`.
- A folder with its own `brink.toml` is another project, so its files aren't part of the story.
- A missing `INCLUDE` is an error on its line, next to the other errors, and doesn't hide them.
