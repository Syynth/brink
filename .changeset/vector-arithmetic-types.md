---
"@brink-lang/web": patch
---

Strict typing now accepts vector and matrix maths with two different types, such
as `vec3 * 2.0`, `mat2 * vec2` and `vec2 / 2`. It used to report E066.
