//! Which types an operator works on, and what it gives (issue #1931).
//!
//! These are the runtime's own rules (`value_ops::binary_op`,
//! `list_ops::list_contains` and `Opcode::Negate` in `brink-runtime`), with
//! one exception: comparing a number or a bool with text runs, but is an
//! error under strict types (RULED 2026-12-31). The test
//! `operators_match_the_runtime` in `brink-compiler` plays every operator with
//! every pair of types and compares.

use brink_ir::{AssignOp, InfixOp};

use super::ty::{TowerTy, Ty, unify};

/// Whether enough is known about `ty` to say which operators it has. A
/// captured piece of `content` is left alone.
pub(crate) fn is_known(ty: &Ty) -> bool {
    !ty.is_unresolved() && *ty != Ty::Content
}

/// The type of `l op r`, or `None` if it would stop the story. Both types
/// have to be [known](is_known). `or` with an option isn't decided here: see
/// [`super::coalesce`].
pub(crate) fn infix(op: InfixOp, l: &Ty, r: &Ty) -> Option<Ty> {
    match op {
        InfixOp::Add => add(l, r),
        InfixOp::Sub => match (l, r) {
            (Ty::List(_), Ty::Int) => Some(l.clone()),
            (Ty::List(_), Ty::List(_)) => Some(unify(l, r)),
            _ => numbers(l, r).or_else(|| same_vector(l, r)),
        },
        InfixOp::Mul => numbers(l, r).or_else(|| multiply_tower(l, r)),
        InfixOp::Div => numbers(l, r).or_else(|| match (l, r) {
            (Ty::Tower(TowerTy::Vec2 | TowerTy::Vec3 | TowerTy::Vec4), Ty::Int | Ty::Float) => {
                Some(l.clone())
            }
            _ => None,
        }),
        InfixOp::Mod => numbers(l, r),
        InfixOp::Intersect => match (l, r) {
            (Ty::List(_), Ty::List(_)) => Some(unify(l, r)),
            _ => None,
        },
        InfixOp::Eq | InfixOp::NotEq => {
            (numbers(l, r).is_some() || same_kind(l, r)).then_some(Ty::Bool)
        }
        InfixOp::Lt | InfixOp::Gt | InfixOp::LtEq | InfixOp::GtEq => (numbers(l, r).is_some()
            || matches!((l, r), (Ty::List(_), Ty::List(_))))
        .then_some(Ty::Bool),
        InfixOp::And | InfixOp::Or => {
            let list = |ty: &Ty| matches!(ty, Ty::List(_));
            let ok = numbers(l, r).is_some()
                || (list(l) && (list(r) || is_printable(r)))
                || (list(r) && is_printable(l));
            ok.then_some(Ty::Bool)
        }
        InfixOp::Has | InfixOp::HasNot => {
            let ok = matches!((l, r), (Ty::List(_), Ty::List(_)))
                || (is_printable(l) && is_printable(r) && (*l == Ty::String || *r == Ty::String));
            ok.then_some(Ty::Bool)
        }
        InfixOp::Coalesce => super::coalesce(l, r).ok(),
    }
}

/// The type of `-x`, or `None` if it would stop the story.
pub(crate) fn negate(ty: &Ty) -> Option<Ty> {
    match ty {
        Ty::Bool => Some(Ty::Int),
        Ty::Int | Ty::Float | Ty::Tower(_) => Some(ty.clone()),
        _ => None,
    }
}

/// The operator that `+=` or `-=` uses.
pub(crate) fn of_assignment(op: AssignOp) -> Option<InfixOp> {
    match op {
        AssignOp::Set => None,
        AssignOp::Add => Some(InfixOp::Add),
        AssignOp::Sub => Some(InfixOp::Sub),
    }
}

fn add(l: &Ty, r: &Ty) -> Option<Ty> {
    match (l, r) {
        (Ty::String, _) if is_printable(r) => Some(Ty::String),
        (_, Ty::String) if is_printable(l) => Some(Ty::String),
        (Ty::List(_), Ty::Int) => Some(l.clone()),
        (Ty::List(_), Ty::List(_)) => Some(unify(l, r)),
        _ => numbers(l, r).or_else(|| same_vector(l, r)),
    }
}

/// What arithmetic on two numbers gives. A bool counts as 0 or 1 (RULED
/// 2026-12-31).
fn numbers(l: &Ty, r: &Ty) -> Option<Ty> {
    match (l, r) {
        (Ty::Int | Ty::Bool, Ty::Int | Ty::Bool) => Some(Ty::Int),
        (Ty::Int | Ty::Bool | Ty::Float, Ty::Int | Ty::Bool | Ty::Float) => Some(Ty::Float),
        _ => None,
    }
}

/// `+` and `-` work on two vectors of the same size and on two quaternions,
/// but not on matrices.
fn same_vector(l: &Ty, r: &Ty) -> Option<Ty> {
    let vector = matches!(
        l,
        Ty::Tower(TowerTy::Vec2 | TowerTy::Vec3 | TowerTy::Vec4 | TowerTy::Quat)
    );
    (vector && l == r).then(|| l.clone())
}

/// `*` with a vector, a matrix or a quaternion. A number can be on either
/// side of a vector, but only to the right of a matrix.
fn multiply_tower(l: &Ty, r: &Ty) -> Option<Ty> {
    use TowerTy::{Mat2, Mat3, Mat4, Quat, Vec2, Vec3, Vec4};
    let kind = match (l, r) {
        (Ty::Tower(l), Ty::Tower(r)) => match (l, r) {
            (Mat2, Vec2) | (Mat3 | Quat, Vec3) | (Mat4, Vec4) => r,
            _ if l == r => l,
            _ => return None,
        },
        (Ty::Tower(t @ (Vec2 | Vec3 | Vec4 | Mat2 | Mat3 | Mat4)), Ty::Int | Ty::Float)
        | (Ty::Int | Ty::Float, Ty::Tower(t @ (Vec2 | Vec3 | Vec4))) => t,
        _ => return None,
    };
    Some(Ty::Tower(*kind))
}

/// Whether a value can be joined to text.
fn is_printable(ty: &Ty) -> bool {
    matches!(ty, Ty::Int | Ty::Float | Ty::Bool | Ty::String)
}

/// Whether both are the same kind of value, whatever they hold: two arrays,
/// two structs. Only then can `==` compare them. Vectors also have to have the
/// same size.
pub(super) fn same_kind(l: &Ty, r: &Ty) -> bool {
    match (l, r) {
        (Ty::Tower(l), Ty::Tower(r)) => l == r,
        _ => std::mem::discriminant(l) == std::mem::discriminant(r),
    }
}
