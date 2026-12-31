//! Whole numbers as they are written, for both surfaces.

/// The value of a number's digits, with a `-` in front if `negative`. `None`
/// if it doesn't fit in 32 bits, which is `E200`.
#[must_use]
pub fn integer(digits: &str, negative: bool) -> Option<i32> {
    let value: i64 = digits.parse().ok()?;
    i32::try_from(if negative { -value } else { value }).ok()
}

/// The value of a number in an expression. A `-` in front of it is an operator
/// of its own, and `under_minus` says that there is one: the lowest number is
/// one further from zero than the highest.
#[must_use]
pub fn integer_literal(digits: &str, under_minus: bool) -> Option<i32> {
    let value = integer(digits, under_minus)?;
    Some(if under_minus {
        value.wrapping_neg()
    } else {
        value
    })
}
