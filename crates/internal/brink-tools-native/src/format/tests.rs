use super::*;

/// Formats `source`, and checks that formatting the result changes nothing.
fn fmt(source: &str) -> String {
    let once = format(source, "  ").expect("no syntax errors");
    assert_eq!(format(&once, "  ").as_deref(), Ok(once.as_str()));
    once
}

#[test]
fn lines_go_one_level_deeper_than_their_bracket() {
    assert_eq!(
        fmt("\
flow main() {
Hello.
      {?
  * [Go] {
 Went.
        }
    * [Stay] Stayed.
   else { Nothing. }
}
-> END
  }
"),
        "\
flow main() {
  Hello.
  {?
    * [Go] {
      Went.
    }
    * [Stay] Stayed.
    else { Nothing. }
  }
  -> END
}
"
    );
}

#[test]
fn brackets_opened_on_one_line_indent_once() {
    assert_eq!(
        fmt("\
fn f() {
return map(items, |x| {
let y = x;
return y;
});
}
"),
        "\
fn f() {
  return map(items, |x| {
    let y = x;
    return y;
  });
}
"
    );
}

#[test]
fn an_else_goes_back_to_the_level_of_its_if() {
    assert_eq!(
        fmt("fn f(a: bool) {\nif a {\nreturn 1;\n} else {\nreturn 2;\n}\n}\n"),
        "fn f(a: bool) {\n  if a {\n    return 1;\n  } else {\n    return 2;\n  }\n}\n"
    );
}

#[test]
fn the_later_lines_of_an_entry_go_deeper_than_its_dash() {
    assert_eq!(
        fmt("flow main() {\n{&\n- First line.\nSecond line.\n- Other.\n}\nAfter.\n}\n"),
        "flow main() {\n  {&\n    - First line.\n      Second line.\n    - Other.\n  }\n  After.\n}\n"
    );
}

#[test]
fn a_bracket_in_prose_is_only_a_character() {
    let source = "flow main() {\n  A smile :( and no more.\n  Then 1) this.\n}\n";
    assert_eq!(fmt(source), source);
}

#[test]
fn comments_move_with_the_code_but_keep_their_inside() {
    assert_eq!(
        fmt("flow main() {\n// one\n/* two\n     three */\nHi. // four\n}\n"),
        "flow main() {\n  // one\n  /* two\n     three */\n  Hi. // four\n}\n"
    );
}

#[test]
fn blank_lines_are_emptied_and_line_endings_stay() {
    assert_eq!(
        fmt("flow main() {\r\n   \r\nHi.\r\n}"),
        "flow main() {\r\n\r\n  Hi.\r\n}"
    );
}

#[test]
fn a_file_with_syntax_errors_is_refused() {
    assert_eq!(
        format("flow main() {\nHi.\n", "  "),
        Err(FormatError::SyntaxErrors)
    );
}

/// A line of only a wide space prints that space, so it isn't an empty line
/// (#3923).
#[test]
fn a_line_of_another_kind_of_space_is_text() {
    assert_eq!(
        fmt("flow main() {\n\u{3000}\n\u{a0}A\n \n}\n"),
        "flow main() {\n  \u{3000}\n  \u{a0}A\n\n}\n"
    );
}
