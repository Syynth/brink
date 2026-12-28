VAR player_hp = 10
VAR healer: fn(int): int = #fn(same)

~ healer = #fn(heal, player_hp)
~ temp after_first = healer(5)
Healed to {after_first}.
~ temp after_second = healer(3)
Healed again to {after_second}.
HP cell is now {player_hp}.
-> END

=== function heal(ref hp: int, amount: int): int ===
~ hp = hp + amount
~ return hp

=== function same(x: int): int ===
~ return x
