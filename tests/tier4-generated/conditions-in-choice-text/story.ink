VAR n = 1
~ temp s = "a {
  - n > 1: many
  - else: one
  }"
{s}
* C {
  - n > 1: many
  - n == 1: one
  } left
* D[ {
  - n == 1: one
  }]
- -> END
