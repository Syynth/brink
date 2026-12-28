---
"@brink-lang/web": patch
---

A line that ends in a tunnel call or a thread now ends after it. Before, when
the tunnel's last line ended in `->->`, or it printed nothing, the next line of
the story ran on.
