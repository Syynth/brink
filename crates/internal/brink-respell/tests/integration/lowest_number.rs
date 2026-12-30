//! The lowest whole number: its digits alone don't fit in 32 bits, so
//! `2147483648` can only stand behind a `-`.

#![allow(clippy::expect_used)]

#[test]
fn the_lowest_whole_number_keeps_one_minus() {
    let out = brink_respell::respell_ink_source("{-2147483648}\n-> END\n").expect("respells");
    assert!(out.contains("{-2147483648}"), "{out}");
}
