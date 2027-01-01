//! Visits that only a game can cause: jumps, and counts that come from a save
//! (#3900). What stories do by themselves is compared with ink in
//! `tests/tier4-generated/visits-*`.

use brink_runtime::{FastRng, Step, Story};

type Res<T> = Result<T, Box<dyn std::error::Error>>;

fn shop() -> Res<Story<FastRng>> {
    let src = "== shop ==\nNever shown.\n= counter\nshop {shop}, counter {shop.counter}\n-> DONE\n";
    let data = brink_compiler::compile("main.ink", |_| Ok(src.to_owned()))?.data;
    let (program, line_tables) = brink_runtime::link(&data)?;
    Ok(Story::new(std::sync::Arc::new(program), line_tables))
}

fn jump_to_counter(story: &mut Story<FastRng>) -> Res<String> {
    story.choose_path_string("shop.counter")?;
    match story.continue_single()? {
        Step::Line(line) => Ok(line.text.trim_end().to_owned()),
        step => Err(format!("expected a line, got {step:?}").into()),
    }
}

/// A jump leaves every knot first, so it visits the knot and the stitch even
/// when the story was there already. inkjs prints the same.
#[test]
fn a_jump_visits_the_knot_around_a_stitch() -> Res<()> {
    let mut story = shop()?;
    assert_eq!(jump_to_counter(&mut story)?, "shop 1, counter 1");
    assert_eq!(jump_to_counter(&mut story)?, "shop 2, counter 2");
    Ok(())
}

#[test]
fn the_knots_count_survives_a_save() -> Res<()> {
    let mut story = shop()?;
    jump_to_counter(&mut story)?;
    let save = story.save_state();

    let mut loaded = shop()?;
    loaded.load_state(&save);
    assert_eq!(jump_to_counter(&mut loaded)?, "shop 2, counter 2");
    Ok(())
}
