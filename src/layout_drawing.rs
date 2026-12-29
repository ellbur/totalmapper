// vim: shiftwidth=2

//! Draws a layout as ASCII art for the terminal: one picture of a QWERTY
//! keyboard per layer, where a layer is one combination of held modifiers.

use std::collections::{BTreeMap, HashMap};
use lazy_static::lazy_static;
use crate::char_production_map::CHAR_ACCESS_MAP;
use crate::fancy_keys as f;
use crate::key_transforms::Mapper;
use crate::keys::{Event, KeyCode, Layout, Pressed, Released};
use KeyCode::*;

// Every row is 75 columns plus the final border, so that a drawing fits an
// 80-column terminal. The width of a key includes its left border.
const KEY_WIDTH: usize = 5;
const TOTAL_WIDTH: usize = 15*KEY_WIDTH + 1;

/// The home keys, which have a bump on a physical keyboard.
const BUMP_KEYS: [KeyCode; 2] = [F, J];

const LEGEND: &str = "\
Keys are placed as on a QWERTY keyboard and show what they type.
====   borders the keys with a bump (F and J on QWERTY)
####   held down to reach the layer
blank  nothing specific to this layer
none   does nothing
";

lazy_static! {
  pub static ref ROWS: Vec<Vec<(KeyCode, usize)>> = physical_rows();
  pub static ref KEY_CHARS: HashMap<(bool, KeyCode), char> =
    CHAR_ACCESS_MAP.iter().map(|(ch, sink)| ((sink.sh, sink.k), *ch)).collect();
}

fn physical_rows() -> Vec<Vec<(KeyCode, usize)>> {
  use crate::fancy_keys::Row;
  use crate::physical_keyboard_layouts::US_KEYBOARD_LAYOUT;

  let row = |left: Option<(KeyCode, usize)>, row: Row, right: (KeyCode, usize)| {
    let mut res: Vec<(KeyCode, usize)> = left.into_iter().collect();
    res.extend(US_KEYBOARD_LAYOUT[&row].iter().map(|k| (*k, KEY_WIDTH)));
    res.push(right);
    res
  };

  vec![
    row(None, Row::USQuertyGrave, (BACKSPACE, 10)),
    row(Some((TAB, 8)), Row::USQuertyQ, (BACKSLASH, 7)),
    row(Some((CAPSLOCK, 9)), Row::USQuertyA, (ENTER, 11)),
    row(Some((LEFTSHIFT, 11)), Row::USQuertyZ, (RIGHTSHIFT, 14)),
    vec![
      (LEFTCTRL, 7), (LEFTMETA, 7), (LEFTALT, 7), (SPACE, 26),
      (RIGHTALT, 7), (RIGHTMETA, 7), (COMPOSE, 7), (RIGHTCTRL, 7)
    ],
  ]
}

/// What pressing a key does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
  /// Switches to another layer, by the name of the modifier alias.
  Alias(String),
  /// Types `keys` with `modifiers` held. Both are empty if nothing happens.
  Keys { modifiers: Vec<KeyCode>, keys: Vec<KeyCode> },
  /// Types several combinations, one after another.
  Sequence(Vec<Action>)
}

struct Layer {
  title: String,
  /// The modifiers with aliases substituted, e.g. `["@shift", "@symbol"]`.
  names: Vec<String>,
  /// The physical key combinations that reach this layer.
  combinations: Vec<Vec<KeyCode>>,
  actions: BTreeMap<KeyCode, Action>
}

/// Draws the layers of `layout`, or only the one named by `only_layer`
/// (e.g. `shift+symbol`, `capslock` or `base`).
pub fn draw_layout(fancy: &f::Layout, layout: &Layout, only_layer: Option<&str>) -> Result<String, String> {
  let aliases = find_aliases(fancy);
  let layers = find_layers(&aliases, layout);

  let selected: Vec<&Layer> = match only_layer {
    Some(wanted) => {
      let selected: Vec<&Layer> = layers.iter().filter(|l| matches_name(l, wanted)).collect();
      if selected.is_empty() {
        let titles: Vec<String> = layers.iter().map(|l| format!("  {}", l.title)).collect();
        return Err(format!("no layer named {}. The layers are:\n{}", wanted, titles.join("\n")));
      }
      selected
    },
    None => {
      let show_base = layers.len() == 1 || remaps_base(&layers, layout);
      layers.iter().skip(if show_base { 0 } else { 1 }).collect()
    }
  };

  let mut res = LEGEND.to_string();
  for layer in selected {
    res.push('\n');
    res.push_str(&draw_layer(layer));
  }
  Ok(res)
}

fn find_aliases(fancy: &f::Layout) -> Vec<(String, Vec<KeyCode>)> {
  let mut aliases: Vec<(String, Vec<KeyCode>)> = fancy.mappings.iter().filter_map(|m| match m {
    f::Mapping::Alias(alias) => Some((alias.to.terminal.clone(), alias.from.keys.clone())),
    _ => None
  }).collect();
  // So that an alias for a combination wins over an alias for part of it
  aliases.sort_by_key(|(_, keys)| std::cmp::Reverse(keys.len()));
  aliases
}

/// The base layer comes first, then the others in the order the layout
/// mentions them.
fn find_layers(aliases: &[(String, Vec<KeyCode>)], layout: &Layout) -> Vec<Layer> {
  let mut combinations: Vec<(Vec<KeyCode>, Vec<KeyCode>)> = vec![];
  for m in &layout.mappings {
    if let Some((key, modifiers)) = m.from.split_last() {
      if !modifiers.is_empty() {
        match combinations.iter_mut().find(|(c, _)| same_elements(c, modifiers)) {
          Some((_, keys)) => keys.push(*key),
          None => combinations.push((modifiers.to_vec(), vec![*key]))
        }
      }
    }
  }

  // Combinations that have the same name, such as left shift and right shift
  // when both are @shift, belong together.
  let mut groups: Vec<(Vec<String>, Vec<Layer>)> = vec![];
  for (modifiers, keys) in combinations {
    let names = name_modifiers(aliases, &modifiers);
    let actions: BTreeMap<KeyCode, Action> =
      keys.iter().map(|k| (*k, find_action(layout, &modifiers, *k))).collect();

    let i = groups.iter().position(|(n, _)| same_elements(n, &names)).unwrap_or_else(|| {
      groups.push((names.clone(), vec![]));
      groups.len() - 1
    });
    let group = &mut groups[i].1;
    match group.iter_mut().find(|l| l.actions == actions) {
      Some(layer) => layer.combinations.push(modifiers),
      None => group.push(Layer { title: String::new(), names, combinations: vec![modifiers], actions })
    }
  }

  let mut res = vec![base_layer(aliases, layout)];
  for (names, mut group) in groups {
    // The aliases only describe a layer that every key behind them reaches.
    let num_combinations: usize = names.iter()
      .map(|n| aliases.iter().filter(|(alias, _)| alias == n).count().max(1))
      .product();
    let is_uniform = group.len() == 1 && group[0].combinations.len() == num_combinations;
    for layer in &mut group {
      layer.title = if is_uniform {
        names.join(" + ")
      }
      else {
        let titles: Vec<String> = layer.combinations.iter()
          .map(|c| c.iter().map(key_name).collect::<Vec<_>>().join(" + "))
          .collect();
        titles.join(" or ")
      };
    }
    res.extend(group);
  }
  res
}

fn base_layer(aliases: &[(String, Vec<KeyCode>)], layout: &Layout) -> Layer {
  let mut actions = BTreeMap::new();
  let mapped = layout.mappings.iter().filter(|m| m.from.len() == 1).map(|m| m.from[0]);
  for key in ROWS.iter().flatten().map(|(k, _)| *k).chain(mapped) {
    actions.insert(key, find_action(layout, &[], key));
  }
  for (name, keys) in aliases {
    if let [key] = keys[..] {
      actions.insert(key, Action::Alias(name.trim_start_matches('@').to_string()));
    }
  }
  Layer { title: "base".to_string(), names: vec![], combinations: vec![], actions }
}

/// Whether the base layer differs from a plain QWERTY keyboard, apart from
/// keys that merely act as modifiers.
fn remaps_base(layers: &[Layer], layout: &Layout) -> bool {
  layout.mappings.iter().any(|m| {
    let is_modifier = layers.iter().flat_map(|l| &l.combinations).any(|c| c.contains(&m.from[0]));
    m.from.len() == 1 && m.from != m.to && !(is_modifier && m.to.is_empty())
  })
}

fn name_modifiers(aliases: &[(String, Vec<KeyCode>)], modifiers: &[KeyCode]) -> Vec<String> {
  let position = |k: &KeyCode| modifiers.iter().position(|m| m == k);
  let mut remaining = modifiers.to_vec();
  let mut named: Vec<(Option<usize>, String)> = vec![];
  for (name, keys) in aliases {
    if keys.iter().all(|k| remaining.contains(k)) {
      remaining.retain(|k| !keys.contains(k));
      named.push((keys.iter().filter_map(position).min(), name.clone()));
    }
  }
  named.extend(remaining.iter().map(|k| (position(k), key_name(k))));
  named.sort();
  named.into_iter().map(|(_, name)| name).collect()
}

fn matches_name(layer: &Layer, wanted: &str) -> bool {
  let normalize = |s: &str| s.trim().trim_start_matches('@').to_lowercase();
  let wanted: Vec<String> = wanted.split('+').map(normalize).collect();
  if layer.combinations.is_empty() {
    return wanted == ["base"];
  }
  let matches = |names: Vec<String>| same_elements(&names, &wanted);
  matches(layer.names.iter().map(|n| normalize(n)).collect())
    || layer.combinations.iter().any(|c| matches(c.iter().map(|k| normalize(&key_name(k))).collect()))
}

/// Runs the real mapper, so the drawing agrees with what `remap` would do.
fn find_action(layout: &Layout, modifiers: &[KeyCode], key: KeyCode) -> Action {
  let mut mapper = Mapper::for_layout(layout);
  let mut held: Vec<KeyCode> = vec![];
  let mut apply = |held: &mut Vec<KeyCode>, key: KeyCode| -> Vec<Event> {
    let events = mapper.step(Pressed(key)).events;
    for ev in &events {
      match ev {
        Pressed(k) => held.push(*k),
        Released(k) => held.retain(|h| h != k)
      }
    }
    events
  };

  for m in modifiers {
    apply(&mut held, *m);
  }

  // `held` after the step is no use for the modifiers of a non-repeating key,
  // so follow the events of the final step one by one.
  let mut held_modifiers: Vec<KeyCode> = held.iter().copied().filter(is_modifier).collect();
  let mut new_modifiers = vec![];
  // The combinations typed so far, for a sequence
  let mut steps: Vec<(Vec<KeyCode>, Vec<KeyCode>)> = vec![];
  let mut down: Vec<KeyCode> = vec![];
  for ev in apply(&mut held, key) {
    match ev {
      Pressed(k) if is_modifier(&k) => {
        held_modifiers.push(k);
        new_modifiers.push(k);
      },
      Pressed(k) => {
        // Keys that are down at the same time are one combination
        if down.is_empty() {
          steps.push((vec![], vec![]));
        }
        down.push(k);
        if let Some((modifiers, keys)) = steps.last_mut() {
          keys.push(k);
          *modifiers = held_modifiers.clone();
        }
      },
      Released(k) => {
        held_modifiers.retain(|h| *h != k);
        down.retain(|h| *h != k);
      }
    }
  }

  if steps.is_empty() {
    steps.push((new_modifiers, vec![]));
  }
  let mut actions: Vec<Action> = steps.into_iter().map(|(modifiers, keys)| {
    let mut modifiers: Vec<KeyCode> = modifiers.into_iter().map(either_side).collect();
    modifiers.sort();
    modifiers.dedup();
    Action::Keys { modifiers, keys }
  }).collect();
  if actions.len() == 1 { actions.remove(0) } else { Action::Sequence(actions) }
}

pub fn is_modifier(k: &KeyCode) -> bool {
  matches!(k, LEFTSHIFT | RIGHTSHIFT | LEFTCTRL | RIGHTCTRL | LEFTALT | RIGHTALT | LEFTMETA | RIGHTMETA)
}

/// Right alt stays distinct because it is often AltGr.
pub fn either_side(modifier: KeyCode) -> KeyCode {
  match modifier {
    RIGHTSHIFT => LEFTSHIFT,
    RIGHTCTRL => LEFTCTRL,
    RIGHTMETA => LEFTMETA,
    k => k
  }
}

fn draw_layer(layer: &Layer) -> String {
  let is_held = |k: &KeyCode| layer.combinations.iter().any(|c| c.contains(k));

  let is_used = |row: &Vec<(KeyCode, usize)>| row.iter().any(|(k, _)| is_held(k) || layer.actions.contains_key(k));
  let first = ROWS.iter().position(is_used).unwrap_or(0);
  let last = ROWS.iter().rposition(is_used).unwrap_or(ROWS.len() - 1);
  let rows = &ROWS[first ..= last];

  let mut notes: Vec<String> = vec![];
  let mut res = format!("{}\n", layer.title);
  let mut previous: &[(KeyCode, usize)] = &[];
  for row in rows {
    res.push_str(&draw_border(previous, row));

    let mut upper = String::new();
    let mut lower = String::new();
    for (key, width) in row {
      let inner = width - 1;
      let (modifiers, text) = if is_held(key) {
        (String::new(), "#".repeat(inner))
      }
      else if let Some(action) = layer.actions.get(key) {
        let label = label_action(action, inner, "+");
        if label.is_cut {
          notes.push(format!("{}: {}", key_name(key), describe_action(action)));
        }
        (label.modifiers, label.text)
      }
      else {
        (String::new(), String::new())
      };
      upper.push_str(&format!("|{:^1$}", modifiers, inner));
      lower.push_str(&format!("|{:^1$}", text, inner));
    }
    // Most rows need no line for modifiers, so save the space
    if upper.chars().any(|c| c != '|' && c != ' ') {
      res.push_str(&format!("{}|\n", upper));
    }
    res.push_str(&format!("{}|\n", lower));
    previous = row;
  }
  res.push_str(&draw_border(previous, &[]));

  for (key, action) in &layer.actions {
    if !ROWS.iter().flatten().any(|(k, _)| k == key) {
      notes.push(format!("{}: {}", key_name(key), describe_action(action)));
    }
  }
  let undrawn_modifiers = layer.combinations.iter().flatten()
    .any(|k| !ROWS.iter().flatten().any(|(k2, _)| k == k2));
  if undrawn_modifiers {
    notes.push("some of the held keys are outside this drawing".to_string());
  }
  res.push_str(&wrap_notes(&notes));
  res
}

fn draw_border(above: &[(KeyCode, usize)], below: &[(KeyCode, usize)]) -> String {
  let mut line = vec!['-'; TOTAL_WIDTH];
  let mut corners = vec![TOTAL_WIDTH - 1];
  for row in &[above, below] {
    let mut x = 0;
    for (key, width) in row.iter() {
      corners.push(x);
      if BUMP_KEYS.contains(key) {
        line[x .. x + width].fill('=');
      }
      x += width;
    }
  }
  for x in corners {
    line[x] = '+';
  }
  line.push('\n');
  line.into_iter().collect()
}

fn wrap_notes(notes: &[String]) -> String {
  let mut res = String::new();
  let mut line = String::new();
  for note in notes {
    if !line.is_empty() && line.len() + 2 + note.len() > TOTAL_WIDTH {
      res.push_str(&line);
      res.push('\n');
      line.clear();
    }
    line.push_str(if line.is_empty() { "  " } else { ", " });
    line.push_str(note);
  }
  if !line.is_empty() {
    res.push_str(&line);
    res.push('\n');
  }
  res
}

pub struct Label {
  pub modifiers: String,
  pub text: String,
  pub is_cut: bool
}

/// `separator` goes between keys that are pressed together.
pub fn label_action(action: &Action, width: usize, separator: &str) -> Label {
  let (modifiers, text) = match action {
    Action::Alias(name) => (String::new(), name.clone()),
    Action::Keys { modifiers, keys } => match (&modifiers[..], &keys[..]) {
      ([], []) => (String::new(), "none".to_string()),
      ([modifier], []) => (String::new(), short_name(modifier, width)),
      (modifiers, []) => (String::new(), label_modifiers(modifiers, width, separator)),
      (modifiers, [key]) => {
        let (modifiers, ch) = fold_shift(modifiers, *key);
        let text = ch.map(|c| c.to_string()).unwrap_or_else(|| short_name(key, width));
        (label_modifiers(&modifiers, width, separator), text)
      },
      (modifiers, keys) => {
        let names: Vec<String> = keys.iter().map(|k| fold_shift(&[], *k).1.map(|c| c.to_string()).unwrap_or_else(|| short_name(k, width))).collect();
        (label_modifiers(modifiers, width, separator), names.join(separator))
      }
    },
    Action::Sequence(steps) => {
      let labels: Vec<String> = steps.iter().map(|step| {
        let label = label_action(step, usize::MAX, separator);
        if label.modifiers.is_empty() { label.text } else { format!("{}{}{}", label.modifiers, separator, label.text) }
      }).collect();
      let is_text = labels.iter().all(|l| l.chars().count() == 1);
      (String::new(), labels.join(if is_text { "" } else { " " }))
    }
  };
  Label {
    is_cut: modifiers.chars().count() > width || text.chars().count() > width,
    modifiers: modifiers.chars().take(width).collect(),
    text: text.chars().take(width).collect()
  }
}

fn label_modifiers(modifiers: &[KeyCode], width: usize, separator: &str) -> String {
  match modifiers {
    [] => String::new(),
    [modifier] => short_name(modifier, width),
    _ => {
      let letters: Vec<&str> = modifiers.iter().map(|m| match m {
        LEFTCTRL => "C",
        LEFTSHIFT => "S",
        LEFTALT => "A",
        LEFTMETA => "M",
        _ => "R"
      }).collect();
      let separated = letters.join(separator);
      if separated.len() <= width { separated } else { letters.concat() }
    }
  }
}

/// The character typed by `key`, and the modifiers other than the shift that
/// is already visible in that character.
fn fold_shift(modifiers: &[KeyCode], key: KeyCode) -> (Vec<KeyCode>, Option<char>) {
  let shift = modifiers.contains(&LEFTSHIFT);
  match KEY_CHARS.get(&(shift, key)) {
    Some(ch) => (modifiers.iter().copied().filter(|m| *m != LEFTSHIFT).collect(), Some(*ch)),
    None => (modifiers.to_vec(), None)
  }
}

pub fn describe_action(action: &Action) -> String {
  match action {
    Action::Alias(name) => format!("@{}", name),
    Action::Keys { modifiers, keys } => {
      let names: Vec<String> = modifiers.iter().chain(keys).map(key_name).collect();
      if names.is_empty() { "none".to_string() } else { names.join("+") }
    },
    Action::Sequence(steps) => steps.iter().map(describe_action).collect::<Vec<_>>().join(" then ")
  }
}

/// The name used in the JSON format.
pub fn key_name(k: &KeyCode) -> String {
  match serde_json::to_value(k) {
    Ok(serde_json::Value::String(name)) => name,
    _ => k.to_string()
  }
}

/// The full name if it fits in `width`, otherwise an abbreviation.
pub fn short_name(k: &KeyCode, width: usize) -> String {
  let (full, short) = match k {
    LEFTSHIFT | RIGHTSHIFT => ("Shift", "Shft"),
    LEFTCTRL | RIGHTCTRL => ("Ctrl", "Ctrl"),
    LEFTMETA | RIGHTMETA => ("Meta", "Meta"),
    LEFTALT => ("Alt", "Alt"),
    RIGHTALT => ("RAlt", "RAlt"),
    ESC => ("Esc", "Esc"),
    TAB => ("Tab", "Tab"),
    ENTER => ("Enter", "Entr"),
    SPACE => ("Space", "Spc"),
    BACKSPACE => ("Backspace", "Bksp"),
    CAPSLOCK => ("CapsLock", "Caps"),
    COMPOSE => ("Menu", "Menu"),
    LEFT => ("Left", "Left"),
    RIGHT => ("Right", "Rght"),
    UP => ("Up", "Up"),
    DOWN => ("Down", "Down"),
    HOME => ("Home", "Home"),
    END => ("End", "End"),
    PAGEUP => ("PageUp", "PgUp"),
    PAGEDOWN => ("PageDown", "PgDn"),
    INSERT => ("Insert", "Ins"),
    DELETE => ("Delete", "Del"),
    SYSRQ => ("PrtSc", "PrSc"),
    MUTE => ("Mute", "Mute"),
    VOLUMEUP => ("Vol+", "Vol+"),
    VOLUMEDOWN => ("Vol-", "Vol-"),
    BRIGHTNESSUP => ("Bri+", "Bri+"),
    BRIGHTNESSDOWN => ("Bri-", "Bri-"),
    PLAYPAUSE => ("Play", "Play"),
    NEXTSONG => ("Next", "Next"),
    PREVIOUSSONG => ("Prev", "Prev"),
    _ => return key_name(k)
  };
  if full.len() <= width { full.to_string() } else { short.to_string() }
}

pub fn same_elements<T: PartialEq>(a: &[T], b: &[T]) -> bool {
  a.len() == b.len() && a.iter().all(|x| b.contains(x))
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::default_fancy_layouts::DEFAULT_LAYOUTS;

  fn draw(json: &str, only_layer: Option<&str>) -> Result<String, String> {
    let fancy = crate::layout_parsing_formatting::parse_layout_from_json(&serde_json::from_str(json).unwrap()).unwrap();
    let layout = crate::fancy_layout_interpreting::convert(&fancy).unwrap();
    draw_layout(&fancy, &layout, only_layer).map(|s| s[LEGEND.len()..].to_string())
  }

  fn titles(drawing: &str) -> Vec<&str> {
    drawing.split("\n\n").map(|s| s.trim_start().lines().next().unwrap()).collect()
  }

  #[test]
  fn draws_caps_for_movement() {
    // The base layer is plain QWERTY, so only the CAPSLOCK layer is drawn
    let expected = r#"
CAPSLOCK
+-------+----+----+----+----+----+----+----+----+----+----+----+----+------+
|       |    |    |    |    |    |    |PgUp| Up |    |    |    |    |      |
+-------++---++---++---++===++---++---++===++---++---++---++---++---+------+
|########|    |    |    |    |    |Home|Left|Down|Rght|End |    |          |
+--------+-+--+-+--+-+--+=+==+-+--+-+--+=+==+-+--+-+--+-+--+-+--+----------+
|          |    |    |    |    |    |Ctrl|    |Ctrl|    |    |             |
|          |    |    |    |    |    |Left|PgDn|Rght|    |    |             |
+----------+----+----+----+----+----+----+----+----+----+----+-------------+
"#;
    assert_eq!(draw(DEFAULT_LAYOUTS["caps-for-movement"], None).unwrap(), expected);
  }

  #[test]
  fn every_builtin_layout_fits_the_terminal() {
    for (name, json) in DEFAULT_LAYOUTS.iter() {
      for line in draw(json, None).unwrap().lines() {
        assert!(line.is_ascii(), "{}: {}", name, line);
        assert!(line.len() <= TOTAL_WIDTH, "{}: {}", name, line);
        if line.starts_with('|') || line.starts_with('+') {
          assert_eq!(line.len(), TOTAL_WIDTH, "{}: {}", name, line);
        }
      }
    }
  }

  #[test]
  fn all_rows_have_the_same_width() {
    for row in ROWS.iter() {
      assert_eq!(row.iter().map(|(_, w)| w).sum::<usize>() + 1, TOTAL_WIDTH);
    }
  }

  #[test]
  fn merges_the_keys_behind_an_alias() {
    let drawing = draw(DEFAULT_LAYOUTS["easy-symbols"], None).unwrap();
    assert_eq!(titles(&drawing), vec!["@symbol"]);
    // Both CAPSLOCK and RIGHTALT are marked
    assert!(drawing.contains("|########|"));
    assert!(drawing.contains("|######|"));
  }

  #[test]
  fn separates_the_keys_behind_an_alias_if_they_differ() {
    let json = r#"{ "mappings": [
      { "from": "LEFTSHIFT", "to": "@shift" },
      { "from": "RIGHTSHIFT", "to": "@shift" },
      { "from": ["@shift", "A"], "to": "B" },
      { "from": ["LEFTSHIFT", "S"], "to": "C" },
      { "from": ["LEFTSHIFT", "CAPSLOCK", "S"], "to": "D" }
    ] }"#;
    let drawing = draw(json, None).unwrap();
    assert_eq!(titles(&drawing), vec!["LEFTSHIFT", "RIGHTSHIFT", "LEFTSHIFT + CAPSLOCK"]);
    assert_eq!(titles(&draw(json, Some("shift")).unwrap()), vec!["LEFTSHIFT", "RIGHTSHIFT"]);
    assert_eq!(titles(&draw(json, Some("rightshift")).unwrap()), vec!["RIGHTSHIFT"]);
  }

  #[test]
  fn selects_a_layer() {
    let json = DEFAULT_LAYOUTS["super-dvorak"];
    for name in ["@shift + @symbol", "symbol+shift", "RIGHTSHIFT+capslock"] {
      assert_eq!(titles(&draw(json, Some(name)).unwrap()), vec!["@shift + @symbol"]);
    }
    assert_eq!(titles(&draw(json, Some("base")).unwrap()), vec!["base"]);
    let err = draw(json, Some("nonsense")).unwrap_err();
    assert!(err.contains("  @shift + @symbol"), "{}", err);
  }

  #[test]
  fn shows_non_repeating_and_absorbing_mappings() {
    let shift = draw(DEFAULT_LAYOUTS["super-dvorak"], Some("shift")).unwrap();
    assert!(shift.contains("| :  | <  | >  | P  | Y  |"), "{}", shift);
    let enter = draw(DEFAULT_LAYOUTS["super-dvorak"], Some("ctrl+movement")).unwrap();
    assert!(enter.contains("Enter") && enter.contains("Ctrl"), "{}", enter);
  }

  #[test]
  fn lists_what_does_not_fit_the_drawing() {
    let json = r#"{ "mappings": [
      { "from": ["CAPSLOCK", "F1"], "to": "MUTE" },
      { "from": ["CAPSLOCK", "A"], "to": "BRIGHTNESS_CYCLE" },
      { "from": ["CAPSLOCK", "S"], "to": [] },
      { "from": ["CAPSLOCK", "D"], "to": ["LEFTCTRL", "LEFTSHIFT", "LEFT"] },
      { "from": ["F2", "D"], "to": "X" }
    ] }"#;
    let drawing = draw(json, None).unwrap();
    assert!(drawing.contains("|########|BRIG|none|Left|"), "{}", drawing);
    assert!(drawing.contains("|C+S |"), "{}", drawing);
    assert!(drawing.contains("\n  A: BRIGHTNESS_CYCLE, F1: MUTE\n"), "{}", drawing);
    assert!(drawing.contains("outside this drawing"), "{}", drawing);
  }

  #[test]
  fn draws_the_base_of_a_layout_without_layers() {
    assert_eq!(titles(&draw(r#"{ "mappings": [] }"#, None).unwrap()), vec!["base"]);
  }

  #[test]
  fn draws_sequences() {
    let drawing = draw(r#"{ "mappings": [
      { "from": ["CAPSLOCK", "Q"], "to": {"sequence": [["LEFTSHIFT", "H"], "I", ["LEFTSHIFT", "1"]]} },
      { "from": ["CAPSLOCK", "W"], "to": {"sequence": ["DOT", "DOT", "DOT"]}, "repeat": "Disabled" },
      { "from": ["CAPSLOCK", "E"], "to": {"sequence": [["LEFTCTRL", "X"], "S"]} }
    ] }"#, Some("capslock")).unwrap();
    assert!(drawing.contains("|Hi! |... |Ctrl|"), "{}", drawing);
    assert!(drawing.contains("E: LEFTCTRL+X then S"), "{}", drawing);
  }
}
