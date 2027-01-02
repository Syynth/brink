// In a choice's text, ink keeps the spaces around a value that prints nothing.
VAR e = ""
* Hi {false:x} b
* Hi {e} there
* One {false:x} {false:y} two
* Go[ {!|} on] away
- -> END
