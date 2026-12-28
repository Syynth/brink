---
"@brink-lang/web": patch
---

Tags in `.ink` files end where ink ends them. `Hello # tag -> next` now goes to
`next`; before, the divert became part of the tag and the story carried on with
the next line. A tag after text in a multi-line `{…}` block is a tag, not text
on screen. `{x} # tag` no longer keeps the `#` in the tag, and a comment after a
tag isn't part of it: write `http:\/\/` to keep an address in a tag.
