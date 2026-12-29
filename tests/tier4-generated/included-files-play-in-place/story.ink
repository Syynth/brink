VAR place_seen = 0
One.
INCLUDE scene.ink
Two.
* main choice
  main text
- after the choices
INCLUDE ending.ink
~ place_seen = 1
{again < 3: -> again}
* last
- INCLUDE scene.ink
Three.
-> END
