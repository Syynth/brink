//! What each built-in function takes, and what it gives (issues #1927, #3885).
//!
//! `len(xs)` and `xs.len()` both come here, with `xs` as the first argument.
//!
//! These are the runtime's own rules: an argument is wrong if it would stop
//! the story, or if it would put a value of another type in an array or a map,
//! or look for one there. The test `built_ins_match_the_runtime` in
//! `brink-compiler` plays every function with every kind of argument and
//! compares. What a function does besides (faults, draws) is in
//! [`super::intrinsics`]. `call` and `bind` take what the function value that
//! they are given takes, so they aren't here.

use super::operators::is_known;
use super::ty::{TowerTy, Ty, assignable, unify_all};

/// What one argument has to be.
#[derive(Debug, Clone)]
pub(super) enum Wants {
    Anything,
    /// This type, or one that can stand for it.
    Type(Ty),
    /// One of several types: what to call them, and whether a type is one.
    OneOf(&'static str, fn(&Ty) -> bool),
    /// A function value that the built-in calls.
    Function {
        /// What it is called with. `Unknown` where that isn't known.
        takes: Vec<Ty>,
        gives: Gives,
    },
}

/// What a function value has to return.
#[derive(Debug, Clone)]
pub(super) enum Gives {
    Anything,
    Type(Ty),
    /// Something that can be passed to it again, as its first argument.
    First,
}

impl Wants {
    /// Whether an argument of type `found` will do. A type that isn't known
    /// always does.
    pub(super) fn accepts(&self, found: &Ty) -> bool {
        if !is_known(found) {
            return true;
        }
        match self {
            Wants::Anything => true,
            Wants::Type(ty) => ty.is_unresolved() || assignable(ty, found),
            Wants::OneOf(_, is_one) => is_one(found),
            Wants::Function { takes, gives } => {
                let Ty::Fn(params, ret, _) = found else {
                    return false;
                };
                let fits = |param: &Ty, ty: &Ty| {
                    param.is_unresolved() || ty.is_unresolved() || assignable(param, ty)
                };
                params.len() == takes.len()
                    && params.iter().zip(takes).all(|(param, ty)| fits(param, ty))
                    && match gives {
                        Gives::Anything => true,
                        Gives::Type(ty) => fits(ty, ret),
                        Gives::First => params.first().is_none_or(|param| fits(param, ret)),
                    }
            }
        }
    }

    /// For a message: `found`, where a parameter that has no type of its own
    /// has the type of what it would be given.
    pub(super) fn fill_in(&self, found: &Ty) -> Ty {
        match (self, found) {
            (Wants::Function { takes, .. }, Ty::Fn(params, ret, row))
                if params.len() == takes.len() =>
            {
                let params = params.iter().zip(takes);
                let params = params.map(|(param, ty)| match param {
                    Ty::Unknown => ty.clone(),
                    param => param.clone(),
                });
                Ty::Fn(params.collect(), ret.clone(), row.clone())
            }
            _ => found.clone(),
        }
    }

    /// For a message: "… has to be …".
    pub(super) fn describe(&self) -> String {
        match self {
            Wants::Anything => "anything".to_owned(),
            Wants::Type(ty) => format!("`{}`", ty.display()),
            Wants::OneOf(words, _) => (*words).to_owned(),
            Wants::Function { takes, gives } => {
                let takes: Vec<_> = takes
                    .iter()
                    .map(|ty| match ty {
                        ty if ty.is_unresolved() => "any value".to_owned(),
                        ty => format!("`{}`", ty.display()),
                    })
                    .collect();
                let takes = takes.join(" and ");
                match gives {
                    Gives::Type(Ty::Option(_)) => {
                        format!("a function that takes {takes} and returns an `Option`")
                    }
                    Gives::Type(ty) => {
                        format!(
                            "a function that takes {takes} and returns `{}`",
                            ty.display()
                        )
                    }
                    Gives::Anything | Gives::First => format!("a function that takes {takes}"),
                }
            }
        }
    }
}

const ARRAY: Wants = Wants::OneOf("an array", |ty| matches!(ty, Ty::Array(_)));
const MAP: Wants = Wants::OneOf("a map", |ty| matches!(ty, Ty::Map(..)));
const LIST: Wants = Wants::OneOf("a list", |ty| matches!(ty, Ty::List(_)));
const RANGE: Wants = Wants::OneOf("a range", |ty| matches!(ty, Ty::Range { .. }));
const NUMBER: Wants = Wants::OneOf("a number", is_number);
const VECTOR: Wants = Wants::OneOf("a vector", |ty| {
    matches!(ty, Ty::Tower(TowerTy::Vec2 | TowerTy::Vec3 | TowerTy::Vec4))
});
const SORTABLE: Wants = Wants::OneOf(
    "an array of values that have an order",
    |ty| matches!(ty, Ty::Array(elem) if has_order(elem)),
);

/// A bool counts as 0 or 1.
fn is_number(ty: &Ty) -> bool {
    matches!(ty, Ty::Int | Ty::Float | Ty::Bool)
}

/// Whether values of this type can be put in order: numbers, text, and arrays
/// of them.
fn has_order(ty: &Ty) -> bool {
    match ty {
        Ty::Array(elem) => has_order(elem),
        ty => is_number(ty) || *ty == Ty::String || ty.is_unresolved(),
    }
}

/// What the built-in `name` wants for each of its arguments, which have the
/// types `args`. What it wants for one can depend on the others: `push` puts
/// an `int` in an `Array<int>`.
#[expect(
    clippy::too_many_lines,
    reason = "a table with one entry for each function"
)]
pub(super) fn wants(name: &str, args: &[Ty]) -> Vec<Wants> {
    let first = args.first().unwrap_or(&Ty::Unknown);
    let elem = || match first {
        Ty::Array(elem) => (**elem).clone(),
        _ => Ty::Unknown,
    };
    let (key, value) = match first {
        Ty::Map(key, value) => ((**key).clone(), (**value).clone()),
        _ => (Ty::Unknown, Ty::Unknown),
    };
    let ty = Wants::Type;
    let vector = |size| ty(Ty::Tower(size));
    // The other arguments have to be what the first is. If that is wrong
    // already, there is nothing to compare them with.
    let like_first = |kind: Wants| {
        if !is_known(first) {
            kind
        } else if kind.accepts(first) {
            ty(first.clone())
        } else {
            Wants::Anything
        }
    };
    let function = |takes, gives| Wants::Function { takes, gives };
    match name {
        "len" => vec![Wants::OneOf("an array, a map, a range or text", |ty| {
            matches!(
                ty,
                Ty::Array(_) | Ty::Map(..) | Ty::Range { .. } | Ty::String
            )
        })],
        "keys" => vec![Wants::OneOf("a map, an array or a range", |ty| {
            matches!(ty, Ty::Map(..) | Ty::Array(_) | Ty::Range { .. })
        })],
        "values" | "clear" => vec![MAP],
        "contains" => {
            let container = Wants::OneOf("an array or a map", |ty| {
                matches!(ty, Ty::Array(_) | Ty::Map(..))
            });
            let needle = if matches!(first, Ty::Map(..)) {
                key
            } else {
                elem()
            };
            vec![container, ty(needle)]
        }
        "push" | "index_of" => vec![ARRAY, ty(elem())],
        "heap_push" => vec![
            SORTABLE,
            if SORTABLE.accepts(first) {
                ty(elem())
            } else {
                Wants::Anything
            },
        ],
        "insert" if matches!(first, Ty::Map(..)) => vec![MAP, ty(key), ty(value)],
        "insert" => {
            let container = Wants::OneOf("an array or a map", |ty| {
                matches!(ty, Ty::Array(_) | Ty::Map(..))
            });
            let index = if matches!(first, Ty::Array(_)) {
                ty(Ty::Int)
            } else {
                Wants::Anything
            };
            vec![container, index, ty(elem())]
        }
        // An array here is an `E149`, which says to use `remove_at`.
        "remove" if matches!(first, Ty::Array(_)) => Vec::new(),
        "remove" | "get" => vec![MAP, ty(key)],
        "contains_value" => vec![MAP, ty(value)],
        "remove_at" => vec![ARRAY, ty(Ty::Int)],
        "char_at" => vec![ty(Ty::String), ty(Ty::Int)],
        "find" => vec![ty(Ty::String), ty(Ty::String)],
        "int" => vec![Wants::OneOf("a number, text or a range", |ty| {
            is_number(ty) || matches!(ty, Ty::String | Ty::Range { .. })
        })],
        "float" | "INT" | "FLOAT" => vec![Wants::OneOf("a number or text", |ty| {
            is_number(ty) || *ty == Ty::String
        })],
        // Two vectors, or one array.
        "min" | "max" if args.len() == 2 => vec![VECTOR, like_first(VECTOR)],
        "min" | "max" | "sort" | "sorted" => vec![SORTABLE],
        "first" | "last" | "pop" | "heap_pop" | "heap_peek" | "shuffle" | "shuffled" => {
            vec![ARRAY]
        }
        "vec2" | "vec3" | "vec4" | "quat" => vec![ty(Ty::Float); args.len()],
        "mat2" => vec![vector(TowerTy::Vec2); args.len()],
        "mat3" => vec![vector(TowerTy::Vec3); args.len()],
        "mat4" => vec![vector(TowerTy::Vec4); args.len()],
        "cross" => vec![vector(TowerTy::Vec3); 2],
        "dot" => vec![VECTOR, like_first(VECTOR)],
        "clamp" => {
            // Two that aren't like the first are one mistake.
            let low = like_first(VECTOR);
            let high = match args.get(1) {
                Some(found) if !low.accepts(found) => Wants::Anything,
                _ => low.clone(),
            };
            vec![VECTOR, low, high]
        }
        "lerp" => {
            let turns = Wants::OneOf("a vector or a `quat`", |ty| {
                VECTOR.accepts(ty) || *ty == Ty::Tower(TowerTy::Quat)
            });
            vec![turns.clone(), like_first(turns), ty(Ty::Float)]
        }
        // A weight and a value, in turn.
        "weighted" => (0..args.len())
            .map(|i| {
                if i % 2 == 0 {
                    ty(Ty::Int)
                } else {
                    Wants::Anything
                }
            })
            .collect(),
        "roll" => vec![Wants::OneOf("a weighted table", |ty| {
            matches!(ty, Ty::Weighted(_))
        })],
        "chance" => vec![NUMBER],
        "pick" => vec![Wants::OneOf("an array, a range or a list", |ty| {
            matches!(ty, Ty::Array(_) | Ty::Range { .. } | Ty::List(_))
        })],
        "non_empty" => vec![RANGE],
        "seed" => vec![ty(Ty::Int)],
        "map" | "map_each" | "each" => {
            vec![ARRAY, function(vec![elem()], Gives::Anything)]
        }
        "filter" => vec![ARRAY, function(vec![elem()], Gives::Type(Ty::Bool))],
        "filter_map" => {
            let gives = Ty::Option(Box::new(Ty::Unknown));
            vec![ARRAY, function(vec![elem()], Gives::Type(gives))]
        }
        "sorted_by" | "sort_by" => {
            let takes = vec![elem(), elem()];
            vec![ARRAY, function(takes, Gives::Type(Ty::Int))]
        }
        "fold" => {
            let start = args.get(1).cloned().unwrap_or(Ty::Unknown);
            let step = function(vec![start, elem()], Gives::First);
            vec![ARRAY, Wants::Anything, step]
        }
        _ => ink_wants(name),
    }
}

/// [`wants`] for ink's own functions.
fn ink_wants(name: &str) -> Vec<Wants> {
    let int = Wants::Type(Ty::Int);
    match name {
        "FLOOR" | "CEILING" => vec![NUMBER],
        "MIN" | "MAX" | "POW" => vec![NUMBER, NUMBER],
        "RANDOM" => vec![int.clone(), int],
        "SEED_RANDOM" => vec![int],
        "TURNS_SINCE" | "READ_COUNT" => vec![Wants::Type(Ty::Divert)],
        "LIST_COUNT" | "LIST_MIN" | "LIST_MAX" | "LIST_ALL" | "LIST_INVERT" | "LIST_RANDOM"
        | "LIST_VALUE" => vec![LIST],
        "LIST_RANGE" => {
            // Text and a divert are taken too, and leave that end open.
            let end = Wants::OneOf("a number or a list", |ty| {
                is_number(ty) || matches!(ty, Ty::List(_) | Ty::String | Ty::Divert)
            });
            vec![LIST, end.clone(), end]
        }
        "LIST_FROM_INT" => vec![Wants::Anything, int],
        _ => Vec::new(),
    }
}

/// What the built-in `name` gives when its arguments have the types `args`.
/// `Unknown` if that depends on a type that isn't known, and for a function
/// that gives nothing, such as `push`.
pub(crate) fn gives(name: &str, args: &[Ty]) -> Ty {
    let first = args.first().unwrap_or(&Ty::Unknown);
    let option = |ty| Ty::Option(Box::new(ty));
    let elem = || match first {
        Ty::Array(elem) => (**elem).clone(),
        _ => Ty::Unknown,
    };
    match name {
        "len" | "int" => Ty::Int,
        "float" | "dot" => Ty::Float,
        "string" | "char_at" => Ty::String,
        "contains" | "contains_value" | "chance" => Ty::Bool,
        "keys" => match first {
            Ty::Map(key, _) => Ty::Array(key.clone()),
            Ty::Array(_) | Ty::Range { .. } => first.clone(),
            _ => Ty::Unknown,
        },
        "values" => match first {
            Ty::Map(_, value) => Ty::Array(value.clone()),
            _ => Ty::Unknown,
        },
        "find" | "index_of" => option(Ty::Int),
        "some" => option(first.clone()),
        "get" => match first {
            Ty::Map(_, value) => Ty::Option(value.clone()),
            _ => option(Ty::Unknown),
        },
        "min" | "max" | "clamp" | "lerp" if args.len() > 1 => match args {
            [Ty::Tower(a), Ty::Tower(b), ..] if a == b => first.clone(),
            _ => Ty::Unknown,
        },
        "first" | "last" | "min" | "max" | "pop" | "heap_pop" | "heap_peek" => option(elem()),
        "pick" => match first {
            Ty::List(_) => option(first.clone()),
            Ty::Range { .. } => option(Ty::Int),
            _ => option(elem()),
        },
        "non_empty" => option(Ty::Range { non_empty: true }),
        "vec2" => Ty::Tower(TowerTy::Vec2),
        "vec3" | "cross" => Ty::Tower(TowerTy::Vec3),
        "vec4" => Ty::Tower(TowerTy::Vec4),
        "quat" => Ty::Tower(TowerTy::Quat),
        "mat2" => Ty::Tower(TowerTy::Mat2),
        "mat3" => Ty::Tower(TowerTy::Mat3),
        "mat4" => Ty::Tower(TowerTy::Mat4),
        "weighted" => {
            let values = args.iter().skip(1).step_by(2).cloned();
            Ty::Weighted(Box::new(unify_all(values)))
        }
        "roll" => match first {
            Ty::Weighted(value) => (**value).clone(),
            _ => Ty::Unknown,
        },
        "shuffled" | "sorted" | "sorted_by" | "filter" => match first {
            Ty::Array(_) => first.clone(),
            _ => Ty::Unknown,
        },
        "map" | "map_each" => match args {
            [Ty::Array(_), Ty::Fn(_, ret, _), ..] => Ty::Array(ret.clone()),
            _ => Ty::Unknown,
        },
        "filter_map" => match args {
            [Ty::Array(_), Ty::Fn(_, ret, _), ..] => match &**ret {
                Ty::Option(value) => Ty::Array(value.clone()),
                _ => Ty::Unknown,
            },
            _ => Ty::Unknown,
        },
        // What the function returns, or the start value if that isn't known.
        "fold" => match args {
            [_, _, Ty::Fn(_, ret, _)] if !ret.is_unknown() => (**ret).clone(),
            _ => args.get(1).cloned().unwrap_or(Ty::Unknown),
        },
        _ => ink_gives(name, args),
    }
}

/// [`gives`] for ink's own functions (issue #3773).
///
/// `SEED_RANDOM` returns nothing. The list that `LIST_FROM_INT` returns is
/// usually named by a string, so its type isn't known here.
fn ink_gives(name: &str, args: &[Ty]) -> Ty {
    match name {
        "TURNS" | "TURNS_SINCE" | "READ_COUNT" | "CHOICE_COUNT" | "RANDOM" | "INT"
        | "LIST_COUNT" | "LIST_VALUE" => Ty::Int,
        "FLOAT" | "POW" => Ty::Float,
        // These don't convert: `FLOOR(2.5)` is the float 2.
        "FLOOR" | "CEILING" => match args {
            [Ty::Float] => Ty::Float,
            [Ty::Int | Ty::Bool] => Ty::Int,
            _ => Ty::Unknown,
        },
        "MIN" | "MAX" => match args {
            [a, b] if is_number(a) && is_number(b) => {
                if *a == Ty::Float || *b == Ty::Float {
                    Ty::Float
                } else {
                    Ty::Int
                }
            }
            _ => Ty::Unknown,
        },
        "LIST_MIN" | "LIST_MAX" | "LIST_ALL" | "LIST_INVERT" | "LIST_RANGE" | "LIST_RANDOM"
        | "LIST_FROM_INT" => match args.first() {
            Some(ty @ Ty::List(_)) => ty.clone(),
            _ => Ty::Unknown,
        },
        _ => Ty::Unknown,
    }
}
