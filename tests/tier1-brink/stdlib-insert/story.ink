VAR arr: Array<int> = #[]
VAR m: Map<string, int> = #{}

~ {
    arr = #[1, 3]
    insert(arr, 1, 2)
    m = #{"a": 1}
    insert(m, "b", 2)
}

Arr is {arr}. Map is {m}.
-> END
