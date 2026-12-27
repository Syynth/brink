VAR arr: Array<int> = #[]
VAR m: Map<string, int> = #{}

~ {
    arr = #[1, 2, 3]
    remove_at(arr, 1)
    m = #{"a": 1, "b": 2}
    remove(m, "a")
}

Arr is {arr}. Map is {m}.
-> END
