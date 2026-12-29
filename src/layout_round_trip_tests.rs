// vim: shiftwidth=2

//! Checks that no part of a layout is lost on its way to the mapper: parsing
//! and formatting the JSON syntax, interpreting it, and saving and reloading
//! /etc/totalmapper.json for the systemd service. That file now holds the
//! layout as written, but up to version 1.8.1 it held the interpreted layout,
//! and those files must keep loading.
//!
//! The struct literals here deliberately list every field, without
//! `..Default::default()`, and the matches have no `_` arm. That way adding a
//! field or variant does not compile until it is added here too. Give new
//! fields a non-default value, or losing them would go unnoticed.

use crate::default_fancy_layouts::{DEFAULT_LAYOUTS, SUPER_DVORAK};
use crate::fancy_keys as f;
use crate::fancy_layout_interpreting::convert;
use crate::key_codes::KeyCode::{self, *};
use crate::keys as s;
use crate::layout_parsing_formatting::{format_layout_as_json, parse_layout_from_json};

fn parse(text: &str) -> f::Layout {
  parse_layout_from_json(&serde_json::from_str(text).unwrap()).unwrap()
}

/// What `add_systemd_service` wrote up to version 1.8.1, loaded again.
fn save_and_reload(layout: &s::Layout) -> s::Layout {
  convert(&parse(&serde_json::to_string_pretty(layout).unwrap())).unwrap()
}

fn assert_survives_saving(mapping: s::Mapping) {
  let layout = s::Layout { mappings: vec![mapping] };
  assert_eq!(save_and_reload(&layout).mappings, layout.mappings);
}

fn assert_survives_formatting(layout: &f::Layout) {
  let json = format_layout_as_json(layout);
  let reparsed = parse_layout_from_json(&json).unwrap_or_else(|e| panic!("{}\nin {}", e, json));
  assert_eq!(&reparsed, layout, "formatted as {}", json);
}

fn all_key_codes() -> Vec<KeyCode> {
  let res: Vec<KeyCode> = (0..=u16::MAX).filter_map(num_traits::FromPrimitive::from_u16).collect();
  assert!(res.len() > 200);
  res
}

fn simple_repeats() -> Vec<s::Repeat> {
  let res = vec![
    s::Repeat::Normal,
    s::Repeat::Disabled,
    s::Repeat::Special { keys: vec![LEFTCTRL, F20], delay_ms: 180, interval_ms: 30 },
    s::Repeat::Special { keys: vec![], delay_ms: 1, interval_ms: 2 },
  ];
  for r in &res {
    // If this stops compiling, add the new variant above.
    match r { s::Repeat::Normal | s::Repeat::Disabled | s::Repeat::Special { .. } => () }
  }
  res
}

fn alias(name: &str) -> f::Modifier {
  f::Modifier::Alias(name.to_owned())
}

fn single_repeats() -> Vec<f::SingleRepeat> {
  let res = vec![
    f::SingleRepeat::Normal,
    f::SingleRepeat::Disabled,
    f::SingleRepeat::Special {
      keys: f::SingleToKeys { initial: vec![alias("@shift"), f::Modifier::Key(LEFTCTRL)], terminal: f::SingleTerminalToKey::Physical(F20) },
      delay_ms: 180,
      interval_ms: 30
    },
    f::SingleRepeat::Special {
      keys: f::SingleToKeys { initial: vec![], terminal: f::SingleTerminalToKey::Null },
      delay_ms: 1,
      interval_ms: 2
    },
  ];
  for r in &res {
    match r { f::SingleRepeat::Normal | f::SingleRepeat::Disabled | f::SingleRepeat::Special { .. } => () }
  }
  res
}

fn row_repeats() -> Vec<f::RowRepeat> {
  let res = vec![
    f::RowRepeat::Normal,
    f::RowRepeat::Disabled,
    f::RowRepeat::Special {
      keys: f::RowToKeys { initial: vec![alias("@shift"), f::Modifier::Key(LEFTCTRL)], terminal: "xy".to_owned() },
      delay_ms: 180,
      interval_ms: 30
    },
  ];
  for r in &res {
    match r { f::RowRepeat::Normal | f::RowRepeat::Disabled | f::RowRepeat::Special { .. } => () }
  }
  res
}

fn absorbings() -> Vec<f::Absorbing> {
  vec![
    f::Absorbing { modifiers: vec![], except_next: vec![] },
    f::Absorbing { modifiers: vec![alias("@shift")], except_next: vec![] },
    f::Absorbing { modifiers: vec![alias("@shift")], except_next: vec![DOT] },
    f::Absorbing { modifiers: vec![alias("@shift"), f::Modifier::Key(TAB)], except_next: vec![DOT, K1] },
  ]
}

fn requires_freshes() -> Vec<Vec<f::Modifier>> {
  vec![vec![], vec![f::Modifier::Key(TAB)], vec![alias("@shift"), f::Modifier::Key(TAB)]]
}

fn alias_mappings() -> Vec<f::Mapping> {
  vec![
    f::Mapping::Alias(f::AliasMapping {
      from: f::AliasFromKeys { keys: vec![LEFTSHIFT] },
      to: f::AliasToKeys { initial: vec![], terminal: "@shift".to_owned() }
    }),
    f::Mapping::Alias(f::AliasMapping {
      from: f::AliasFromKeys { keys: vec![CAPSLOCK, K2] },
      to: f::AliasToKeys { initial: vec![RIGHTSHIFT, F13], terminal: "@shift".to_owned() }
    }),
  ]
}

/// One layout per mapping: every kind of mapping, with every combination of
/// the values above.
fn fancy_layouts() -> Vec<f::Layout> {
  let modifiers = vec![alias("@shift"), f::Modifier::Key(TAB)];
  let mut mappings = vec![];

  for absorbing in absorbings() {
    for requires_fresh in requires_freshes() {
      for repeat in single_repeats() {
        for terminal in [f::SingleTerminalToKey::Physical(K3), f::SingleTerminalToKey::Null] {
          let initial = match terminal {
            f::SingleTerminalToKey::Physical(_) => vec![alias("@shift"), f::Modifier::Key(LEFTALT)],
            f::SingleTerminalToKey::Null => vec![],
          };
          mappings.push(f::Mapping::Single(f::SingleMapping {
            from: f::SingleFromKeys { modifiers: modifiers.clone(), key: COMMA },
            to_before: vec![],
            to: f::SingleToKeys { initial, terminal },
            repeat: repeat.clone(),
            absorbing: absorbing.clone(),
            requires_fresh: requires_fresh.clone()
          }));
        }
      }
      for repeat in single_repeats() {
        mappings.push(f::Mapping::Single(f::SingleMapping {
          from: f::SingleFromKeys { modifiers: modifiers.clone(), key: COMMA },
          to_before: vec![
            f::SingleToKeys { initial: vec![], terminal: f::SingleTerminalToKey::Physical(DOT) },
            f::SingleToKeys { initial: vec![alias("@shift"), f::Modifier::Key(LEFTALT)], terminal: f::SingleTerminalToKey::Physical(K3) },
          ],
          to: f::SingleToKeys { initial: vec![alias("@shift")], terminal: f::SingleTerminalToKey::Physical(DOT) },
          repeat,
          absorbing: absorbing.clone(),
          requires_fresh: requires_fresh.clone()
        }));
      }
      for repeat in row_repeats() {
        for row in [f::Row::USQuertyGrave, f::Row::USQuerty1, f::Row::USQuertyQ, f::Row::USQuertyA, f::Row::USQuertyZ] {
          match row {
            f::Row::USQuertyGrave | f::Row::USQuerty1 | f::Row::USQuertyQ | f::Row::USQuertyA | f::Row::USQuertyZ => ()
          }
          mappings.push(f::Mapping::Row(f::RowMapping {
            from: f::RowFromKeys { modifiers: modifiers.clone(), row },
            to: f::RowToKeys { initial: vec![alias("@shift"), f::Modifier::Key(LEFTALT)], terminal: "a c".to_owned() },
            repeat: repeat.clone(),
            absorbing: absorbing.clone(),
            requires_fresh: requires_fresh.clone()
          }));
        }
      }
    }
  }
  for repeat in single_repeats() {
    mappings.push(f::Mapping::RepeatOnlySingle(f::RepeatOnlySingleMapping {
      from: f::SingleFromKeys { modifiers: modifiers.clone(), key: COMMA },
      repeat
    }));
  }
  for m in &mappings {
    match m {
      f::Mapping::Alias(_) | f::Mapping::Single(_) | f::Mapping::Row(_) | f::Mapping::RepeatOnlySingle(_) => ()
    }
  }

  mappings.into_iter().map(|m| {
    let mut mappings = alias_mappings();
    mappings.push(m);
    f::Layout { mappings }
  }).collect()
}

#[test]
fn every_field_survives_saving() {
  for repeat in simple_repeats() {
    assert_survives_saving(s::Mapping {
      from: vec![LEFTSHIFT, TAB, W],
      to_before: vec![vec![DOT], vec![LEFTSHIFT, K1]],
      to: vec![LEFTSHIFT, COMMA],
      repeat,
      absorbing: vec![LEFTSHIFT, TAB],
      absorbing_except_next: vec![E, K1],
      requires_fresh: vec![TAB, LEFTSHIFT]
    });
  }
}

#[test]
fn every_key_code_survives_saving() {
  for k in all_key_codes() {
    let other = if k == A { B } else { A };
    assert_survives_saving(s::Mapping {
      from: vec![k, other],
      to_before: vec![vec![k]],
      to: vec![other, k],
      repeat: s::Repeat::Special { keys: vec![k], delay_ms: 180, interval_ms: 30 },
      absorbing: vec![k],
      absorbing_except_next: vec![k],
      requires_fresh: vec![k]
    });
  }
}

#[test]
fn every_kind_of_mapping_survives_interpreting_and_saving() {
  for layout in fancy_layouts() {
    let interpreted = convert(&layout).unwrap();
    assert_eq!(save_and_reload(&interpreted).mappings, interpreted.mappings, "layout: {:?}", layout);
  }
}

#[test]
fn every_kind_of_mapping_survives_formatting() {
  for layout in fancy_layouts() {
    assert_survives_formatting(&layout);
  }
}

#[test]
fn every_key_code_survives_formatting() {
  for k in all_key_codes() {
    assert_survives_formatting(&f::Layout { mappings: vec![
      f::Mapping::Single(f::SingleMapping {
        from: f::SingleFromKeys { modifiers: vec![f::Modifier::Key(k)], key: k },
        to_before: vec![f::SingleToKeys { initial: vec![], terminal: f::SingleTerminalToKey::Physical(k) }],
        to: f::SingleToKeys { initial: vec![f::Modifier::Key(k)], terminal: f::SingleTerminalToKey::Physical(k) },
        repeat: f::SingleRepeat::Normal,
        absorbing: f::Absorbing { modifiers: vec![f::Modifier::Key(k)], except_next: vec![k] },
        requires_fresh: vec![f::Modifier::Key(k)]
      })
    ] });
  }
}

/// The other tests only compare before with after, so they would not notice a
/// field that `convert` drops from the start.
#[test]
fn every_field_reaches_the_interpreted_mapping() {
  let expected = |last: KeyCode| s::Mapping {
    from: vec![LEFTSHIFT, TAB, last],
    to_before: vec![],
    to: vec![LEFTSHIFT, LEFTALT, X],
    repeat: s::Repeat::Special { keys: vec![LEFTSHIFT, LEFTCTRL, Y], delay_ms: 180, interval_ms: 30 },
    absorbing: vec![LEFTSHIFT],
    absorbing_except_next: vec![DOT],
    requires_fresh: vec![TAB]
  };

  let single = parse(r#"{ "mappings": [
    { "from": "LEFTSHIFT", "to": "@shift" },
    { "from": ["@shift", "TAB", "W"], "to": ["@shift", "LEFTALT", "X"],
      "repeat": { "Special": { "keys": ["@shift", "LEFTCTRL", "Y"], "delay_ms": 180, "interval_ms": 30 } },
      "absorbing": { "modifiers": "@shift", "except_next": "DOT" }, "requires_fresh": "TAB" }
  ] }"#);
  assert_eq!(convert(&single).unwrap().mappings, vec![expected(W)]);

  let row = parse(r#"{ "mappings": [
    { "from": "LEFTSHIFT", "to": "@shift" },
    { "from": ["@shift", "TAB", { "row": "Q" }], "to": ["@shift", "LEFTALT", { "letters": "xx" }],
      "repeat": { "Special": { "keys": ["@shift", "LEFTCTRL", { "letters": "yy" }], "delay_ms": 180, "interval_ms": 30 } },
      "absorbing": { "modifiers": "@shift", "except_next": "DOT" }, "requires_fresh": "TAB" }
  ] }"#);
  assert_eq!(convert(&row).unwrap().mappings, vec![expected(Q), expected(W)]);

  let repeat_only = parse(r#"{ "mappings": [
    { "from": ["LEFTSHIFT", "TAB", "W"], "to": ["LEFTSHIFT", "LEFTALT", "X"],
      "absorbing": { "modifiers": "LEFTSHIFT", "except_next": "DOT" }, "requires_fresh": "TAB" },
    { "from": ["LEFTSHIFT", "TAB", "W"],
      "repeat": { "Special": { "keys": ["LEFTSHIFT", "LEFTCTRL", "Y"], "delay_ms": 180, "interval_ms": 30 } } }
  ] }"#);
  assert_eq!(convert(&repeat_only).unwrap().mappings, vec![expected(W)]);
}

#[test]
fn default_layouts_survive_formatting_and_saving() {
  for (name, text) in DEFAULT_LAYOUTS.iter() {
    let layout = parse(text);
    assert_survives_formatting(&layout);
    let interpreted = convert(&layout).unwrap();
    assert_eq!(save_and_reload(&interpreted).mappings, interpreted.mappings, "layout: {}", name);
  }
}

#[test]
fn angle_brackets_without_lifting_shift_when_saved_interpreted() {
  use s::Event::{Pressed, Released};
  let layout = save_and_reload(&convert(&parse(SUPER_DVORAK)).unwrap());
  let mut mapper = crate::key_transforms::Mapper::for_layout(&layout);
  let mut output = vec![];
  for ev in [Pressed(LEFTSHIFT), Pressed(W), Released(W), Pressed(E), Released(E)] {
    output.extend(mapper.step(ev).events);
  }
  assert_eq!(output, vec![Pressed(LEFTSHIFT), Pressed(COMMA), Released(COMMA), Pressed(DOT), Released(DOT)]);
}

#[test]
fn default_layouts_survive_being_saved_for_systemd() {
  use crate::layout_loading::{load_default_layout, load_layout_from_file};
  let path = std::env::temp_dir().join(format!("totalmapper-test-{}.json", std::process::id()));
  let path = path.to_str().unwrap();
  for (name, text) in DEFAULT_LAYOUTS.iter() {
    let original = load_default_layout(name).unwrap();
    crate::udev_utils::write_layout_source(path, &original.source).unwrap();
    let reloaded = load_layout_from_file(path);
    std::fs::remove_file(path).unwrap();
    let reloaded = reloaded.unwrap();
    assert_eq!(reloaded.source.trim_end(), text.trim_end(), "layout: {}", name);
    assert_eq!(reloaded.layout.mappings, original.layout.mappings, "layout: {}", name);
  }
}
