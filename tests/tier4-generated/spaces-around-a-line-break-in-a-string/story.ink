~ temp s = "a {true:
  - y
  } b"
{s ? "a ": A space before the break.|None before it.}
{s ? " b": A space after the break.|None after it.}
[{s}]
* C {true:
  - y
  } tail
- -> END
