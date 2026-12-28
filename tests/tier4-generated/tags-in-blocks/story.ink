VAR x = 3
{x} # value
{x > 2:
  Text in a block. # one # two {x}
  {x} more. # three
- else:
  no
}
{
- x > 2: On the arm's line. # four
}
{stopping:
- First. # five
- Second. # six
}
Inline {true: branch # seven {x} v}
-> END
