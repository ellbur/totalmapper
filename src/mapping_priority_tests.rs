// vim: shiftwidth=2

// When several mappings match, the more specific one should win, wherever it
// is in the layout. These tests go through the JSON layout format, so they
// describe what someone writing a layout sees.

#[cfg(test)]
mod tests {
  use crate::default_fancy_layouts::DEFAULT_LAYOUTS;
  use crate::fancy_layout_interpreting::convert;
  use crate::key_transforms::Mapper;
  use crate::keys::{Event, KeyCode, Layout, Mapping, Pressed, Released};
  use crate::layout_parsing_formatting::parse_layout_from_json;
  use KeyCode::*;

  fn layout(mappings: &[&str]) -> Layout {
    let json = format!(r#"{{ "mappings": [{}] }}"#, mappings.join(","));
    convert(&parse_layout_from_json(&serde_json::from_str(&json).unwrap()).unwrap()).unwrap()
  }

  fn default_layout(name: &str, customizations: &[&str]) -> Layout {
    let json = serde_json::from_str(DEFAULT_LAYOUTS[name]).unwrap();
    let mut res = convert(&parse_layout_from_json(&json).unwrap()).unwrap();
    res.mappings.extend(layout(customizations).mappings);
    res
  }

  // The key typed by pressing the last of `keys` while holding the others,
  // which are pressed in order.
  fn typed(layout: &Layout, keys: &[KeyCode]) -> Option<KeyCode> {
    let mut mapper = Mapper::for_layout(layout);
    let events = keys.iter().map(|k| mapper.step(Pressed(*k)).events).last().unwrap();
    last_pressed(&events)
  }

  fn last_pressed(events: &[Event]) -> Option<KeyCode> {
    events.iter().rev().find_map(|ev| match ev {
      Pressed(k) => Some(*k),
      Released(_) => None
    })
  }

  // Runs `check` with the mappings in the given order and in reverse.
  fn in_both_orders(mappings: &[&str], check: impl Fn(&Layout)) {
    check(&layout(mappings));
    let reversed: Vec<&str> = mappings.iter().rev().copied().collect();
    check(&layout(&reversed));
  }

  const PLAIN_J: &str = r#"{ "from": "J", "to": "H" }"#;
  const TAB_J: &str = r#"{ "from": ["TAB", "J"], "to": "LEFT" }"#;
  const SHIFT_TAB_J: &str = r#"{ "from": ["LEFTSHIFT", "TAB", "J"], "to": "HOME" }"#;

  #[test]
  fn combination_beats_plain_key() {
    in_both_orders(&[PLAIN_J, TAB_J], |l| {
      assert_eq!(typed(l, &[J]), Some(H));
      assert_eq!(typed(l, &[TAB, J]), Some(LEFT));
    });
  }

  #[test]
  fn longer_combination_beats_the_one_it_extends() {
    in_both_orders(&[PLAIN_J, TAB_J, SHIFT_TAB_J], |l| {
      assert_eq!(typed(l, &[J]), Some(H));
      assert_eq!(typed(l, &[TAB, J]), Some(LEFT));
      // The order in which the modifiers are pressed makes no difference
      assert_eq!(typed(l, &[LEFTSHIFT, TAB, J]), Some(HOME));
      assert_eq!(typed(l, &[TAB, LEFTSHIFT, J]), Some(HOME));
    });
  }

  #[test]
  fn other_held_keys_do_not_get_in_the_way() {
    in_both_orders(&[PLAIN_J, TAB_J], |l| {
      assert_eq!(typed(l, &[LEFTSHIFT, J]), Some(H));
      assert_eq!(typed(l, &[LEFTCTRL, TAB, J]), Some(LEFT));
      assert_eq!(typed(l, &[TAB, LEFTCTRL, J]), Some(LEFT));
    });
  }

  #[test]
  fn plain_key_is_back_after_releasing_the_modifier() {
    in_both_orders(&[PLAIN_J, TAB_J], |l| {
      let mut mapper = Mapper::for_layout(l);
      let mut results = vec![];
      for ev in [Pressed(TAB), Pressed(J), Released(J), Released(TAB), Pressed(J), Released(J), Pressed(TAB), Pressed(J)] {
        let is_j = ev == Pressed(J);
        let events = mapper.step(ev).events;
        if is_j {
          results.push(last_pressed(&events));
        }
      }
      assert_eq!(results, vec![Some(LEFT), Some(H), Some(LEFT)]);
    });
  }

  #[test]
  fn combination_beats_row() {
    in_both_orders(&[r#"{ "from": {"row": "A"}, "to": {"letters": "aoeuidhtns"} }"#, TAB_J], |l| {
      assert_eq!(typed(l, &[J]), Some(H));
      assert_eq!(typed(l, &[TAB, J]), Some(LEFT));
      assert_eq!(typed(l, &[TAB, K]), Some(T));
    });
  }

  #[test]
  fn combination_with_alias_beats_plain_key() {
    in_both_orders(&[
      r#"{ "from": "LEFTSHIFT", "to": "@shift" }"#,
      r#"{ "from": "RIGHTSHIFT", "to": "@shift" }"#,
      r#"{ "from": ["@shift", "SPACE"], "to": "BACKSPACE" }"#,
      r#"{ "from": "SPACE", "to": "ENTER" }"#
    ], |l| {
      assert_eq!(typed(l, &[SPACE]), Some(ENTER));
      assert_eq!(typed(l, &[LEFTSHIFT, SPACE]), Some(BACKSPACE));
      assert_eq!(typed(l, &[RIGHTSHIFT, SPACE]), Some(BACKSPACE));
    });
  }

  #[test]
  fn later_mapping_replaces_one_for_the_same_keys() {
    let l = layout(&[PLAIN_J, TAB_J, r#"{ "from": ["TAB", "J"], "to": "RIGHT" }"#]);
    assert_eq!(typed(&l, &[TAB, J]), Some(RIGHT));
    assert_eq!(typed(&l, &[J]), Some(H));
  }

  #[test]
  fn customizing_a_plain_key_keeps_its_combinations() {
    let original = default_layout("super-dvorak", &[]);
    let customized = default_layout("super-dvorak", &[r#"{ "from": "J", "to": "ESC" }"#]);
    assert_eq!(typed(&original, &[J]), Some(H));
    assert_eq!(typed(&customized, &[J]), Some(ESC));
    for (held, expected) in [
      (vec![LEFTSHIFT], H),
      (vec![RIGHTSHIFT], H),
      (vec![CAPSLOCK], K0),
      (vec![TAB], LEFT),
      (vec![CAPSLOCK, TAB], BACKSPACE),
      (vec![GRAVE], H)
    ] {
      let keys = [held, vec![J]].concat();
      assert_eq!(typed(&original, &keys), Some(expected), "{:?}", keys);
      assert_eq!(typed(&customized, &keys), Some(expected), "{:?}", keys);
    }
  }

  // Holding exactly the keys of a mapping must trigger that mapping. This
  // also catches mappings in the built-in layouts that can never apply.
  #[test]
  fn every_builtin_mapping_applies_in_any_order() {
    for name in DEFAULT_LAYOUTS.keys() {
      let original = default_layout(name, &[]);
      let reversed = Layout { mappings: original.mappings.iter().rev().cloned().collect::<Vec<Mapping>>() };
      for l in [&original, &reversed] {
        for m in &l.mappings {
          assert_eq!(typed(l, &m.from), m.to.last().copied(), "{}: {:?}", name, m.from);
        }
      }
    }
  }
}
