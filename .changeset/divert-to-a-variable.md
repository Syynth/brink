---
"@brink-lang/web": patch
---

Diverts through a variable:

- `->-> x` works when `x` is a variable. It used to fail when played.
- A divert written ahead of `~ temp x`, or in a stitch when the knot declares
  `x`, is now a compile error, as it is in ink. So is `-> x` used as a value
  when `x` is a variable. These used to fail when played, or give a wrong answer.
- Reading a field (`p.n`) ahead of `~ temp p` now gets the E193 warning that
  reading `p` gets.
