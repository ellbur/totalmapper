// vim: shiftwidth=2

//! The changes that `edit-layout` can make to a layout, without the user
//! interface. Mappings that are not changed keep their JSON text exactly as
//! it was written.

use serde_json::Value;
use crate::char_production_map::CHAR_ACCESS_MAP;
use crate::fancy_keys::{self as f, Mapping, Modifier};
use crate::fancy_layout_interpreting::convert_with_sources;
use crate::keys::{self as s, KeyCode};
use crate::layout_drawing::{either_side, is_modifier, key_name, same_elements, Action, KEY_CHARS};
use crate::layout_parsing_formatting::{format_mapping, mapping_all_used_aliases, parse_key_code, parse_layout_from_json};
use crate::physical_keyboard_layouts::US_KEYBOARD_LAYOUT;
use KeyCode::*;

/// Aliases that are offered even if the layout does not define them yet.
/// Using one adds its definition.
const STANDARD_ALIASES: [(&str, [KeyCode; 2]); 2] = [
  ("@shift", [LEFTSHIFT, RIGHTSHIFT]),
  ("@ctrl", [LEFTCTRL, RIGHTCTRL])
];

pub const EMPTY_LAYOUT: &str = "{\n  \"mappings\": [\n  ]\n}\n";

#[derive(Debug, Clone)]
struct Entry {
  /// The JSON, including the white space before it
  text: String,
  mapping: Mapping
}

#[derive(Debug, Clone)]
pub struct EditableLayout {
  /// The text up to the first mapping
  before: String,
  entries: Vec<Entry>,
  /// The text after the last mapping
  after: String,
  layout: s::Layout,
  /// For each mapping in `layout`, the index of the entry it comes from
  sources: Vec<usize>
}

/// What the layout does with a key while a combination of modifiers is held.
#[derive(Debug, Clone, PartialEq)]
pub enum Cell {
  /// The key is one of the modifiers
  Held,
  /// No mapping for exactly this combination
  Empty,
  Mapped {
    /// For a short label. Doesn't tell apart left and right modifiers
    action: Action,
    /// The exact keys, in order. More than one combination for a sequence
    to: Vec<Vec<KeyCode>>,
    /// The mapping is written for other modifiers that amount to the same
    /// keys, e.g. for `@shift` when looking at `LEFTSHIFT`
    is_inherited: bool,
    /// Physical combinations that do something else, e.g. `LEFTSHIFT` when
    /// looking at `@shift`
    exceptions: Vec<Vec<KeyCode>>,
    entry: usize
  }
}

/// A code as entered by the user.
#[derive(Debug, Clone, PartialEq)]
pub enum Code {
  /// Makes the key a modifier with this name
  Alias(String),
  Keys(f::SingleToKeys),
  /// Typed one after another. At least two
  Sequence(Vec<f::SingleToKeys>)
}

/// Separates the steps of a sequence in a code.
pub const DIVIDER: &str = "→";

impl EditableLayout {
  pub fn parse(source: &str) -> Result<EditableLayout, String> {
    let json: Value = serde_json::from_str(source).map_err(|e| e.to_string())?;
    let fancy = parse_layout_from_json(&json)?;
    let (layout, sources) = convert_with_sources(&fancy)?;

    // `mappings` is the only field, so these are the brackets around it
    let start = source.find('[').unwrap() + 1;
    let end = source.rfind(']').unwrap();
    let mut texts = split_elements(&source[start .. end]);
    let mut after = source[end ..].to_string();
    if let Some(last) = texts.last_mut() {
      let trimmed = last.trim_end().len();
      after.insert_str(0, &last[trimmed ..]);
      last.truncate(trimmed);
    }
    if fancy.mappings.is_empty() {
      texts.clear();
    }
    if texts.len() != fancy.mappings.len() {
      return Err("could not separate the mappings".to_string());
    }

    Ok(EditableLayout {
      before: source[.. start].to_string(),
      entries: texts.into_iter().zip(fancy.mappings).map(|(text, mapping)| Entry { text, mapping }).collect(),
      after,
      layout,
      sources
    })
  }

  /// The JSON text to save.
  pub fn text(&self) -> String {
    render(&self.before, &self.entries, &self.after)
  }

  /// The JSON of one mapping, on a single line.
  pub fn entry_text(&self, entry: usize) -> String {
    self.entries[entry].text.trim().lines().map(|l| l.trim()).collect::<Vec<_>>().join(" ")
  }

  /// The names and keys of the modifier aliases, including standard ones that
  /// can be added.
  pub fn aliases(&self) -> Vec<(String, Vec<Vec<KeyCode>>)> {
    let mut res: Vec<(String, Vec<Vec<KeyCode>>)> = vec![];
    for (name, keys) in STANDARD_ALIASES.iter() {
      if !self.defines_alias(name) && !keys.iter().any(|k| self.is_mapped_alone(*k)) {
        res.push((name.to_string(), keys.iter().map(|k| vec![*k]).collect()));
      }
    }
    for entry in &self.entries {
      if let Mapping::Alias(alias) = &entry.mapping {
        match res.iter_mut().find(|(name, _)| *name == alias.to.terminal) {
          Some((_, keys)) => keys.push(alias.from.keys.clone()),
          None => res.push((alias.to.terminal.clone(), vec![alias.from.keys.clone()]))
        }
      }
    }
    // So that they stay in place when their definition is added
    res.sort_by_key(|(name, _)| STANDARD_ALIASES.iter().position(|(n, _)| n == name).unwrap_or(STANDARD_ALIASES.len()));
    res
  }

  fn defines_alias(&self, name: &str) -> bool {
    self.entries.iter().any(|e| matches!(&e.mapping, Mapping::Alias(a) if a.to.terminal == name))
  }

  fn is_mapped_alone(&self, key: KeyCode) -> bool {
    self.layout.mappings.iter().any(|m| m.from == [key])
      || self.entries.iter().any(|e| matches!(&e.mapping, Mapping::Alias(a) if a.from.keys == [key]))
  }

  /// The combinations of modifiers that have mappings, in the order the
  /// layout mentions them, after the one without modifiers.
  pub fn layers(&self) -> Vec<Vec<Modifier>> {
    let mut res: Vec<Vec<Modifier>> = vec![vec![]];
    for entry in &self.entries {
      let modifiers = written_modifiers(&entry.mapping);
      if !res.iter().any(|l| same_elements(l, &modifiers)) {
        res.push(modifiers);
      }
    }
    res
  }

  /// All keys that have a mapping, with any modifiers.
  pub fn mapped_keys(&self) -> Vec<KeyCode> {
    let mut res: Vec<KeyCode> = self.layout.mappings.iter().filter_map(|m| m.from.last().copied()).collect();
    res.sort();
    res.dedup();
    res
  }

  /// The keys behind one modifier: any one of these combinations reaches it.
  pub fn modifier_keys(&self, modifier: &Modifier) -> Vec<Vec<KeyCode>> {
    match modifier {
      Modifier::Key(k) => vec![vec![*k]],
      Modifier::Alias(name) => self.aliases().into_iter()
        .find(|(n, _)| n == name).map(|(_, keys)| keys).unwrap_or_default()
    }
  }

  /// The physical key combinations that amount to `modifiers`.
  pub fn combinations(&self, modifiers: &[Modifier]) -> Vec<Vec<KeyCode>> {
    let mut res: Vec<Vec<KeyCode>> = vec![vec![]];
    for modifier in modifiers {
      let options = self.modifier_keys(modifier);
      res = res.iter().flat_map(|c| {
        options.iter().map(move |o| c.iter().chain(o).copied().collect())
      }).collect();
    }
    res
  }

  pub fn cell(&self, modifiers: &[Modifier], key: KeyCode) -> Cell {
    let combinations = self.combinations(modifiers);
    if combinations.iter().any(|c| c.contains(&key)) {
      return Cell::Held;
    }

    // The mapper picks the last of several mappings with the same keys
    let winners: Vec<Option<usize>> = combinations.iter().map(|c| {
      self.layout.mappings.iter().rposition(|m| match m.from.split_last() {
        Some((k, held)) => *k == key && same_elements(held, c),
        None => false
      })
    }).collect();

    let action = |entry: usize, winner: Option<usize>| match (&self.entries[entry].mapping, winner) {
      (Mapping::Alias(alias), _) => Action::Alias(alias.to.terminal.trim_start_matches('@').to_string()),
      (_, Some(i)) => {
        let m = &self.layout.mappings[i];
        if m.to_before.is_empty() {
          describe_keys(&m.to)
        }
        else {
          Action::Sequence(m.to_before.iter().chain(Some(&m.to)).map(|step| describe_keys(step)).collect())
        }
      },
      (_, None) => describe_keys(&[])
    };

    let to = |winner: Option<usize>| winner.map_or(vec![], |i| {
      let m = &self.layout.mappings[i];
      m.to_before.iter().chain(Some(&m.to)).filter(|step| !step.is_empty()).cloned().collect()
    });

    match self.find_main_entry(modifiers, key) {
      Some(entry) => {
        let own = self.sources.iter().enumerate().position(|(i, source)| {
          *source == entry && self.layout.mappings[i].from.last() == Some(&key)
        });
        let exceptions = combinations.iter().zip(&winners)
          .filter(|(_, w)| w.map_or(false, |w| {
            self.sources[w] != entry && !self.own_entries(modifiers, key).contains(&self.sources[w])
          }))
          .map(|(c, _)| c.clone())
          .collect();
        // A mapping that only sets `repeat` has nothing of its own if it
        // applies to a mapping written for other modifiers
        let shown = own.or(winners.first().copied().flatten());
        Cell::Mapped { action: action(entry, shown), to: to(shown), is_inherited: false, exceptions, entry }
      },
      None => match winners.iter().flatten().next() {
        Some(winner) => {
          let entry = self.sources[*winner];
          let exceptions = combinations.iter().zip(&winners)
            .filter(|(_, w)| w.map(|w| self.sources[w]) != Some(entry))
            .map(|(c, _)| c.clone())
            .collect();
          Cell::Mapped { action: action(entry, Some(*winner)), to: to(Some(*winner)), is_inherited: true, exceptions, entry }
        },
        None => Cell::Empty
      }
    }
  }

  /// The entries written for exactly these modifiers.
  fn own_entries(&self, modifiers: &[Modifier], key: KeyCode) -> Vec<usize> {
    (0 .. self.entries.len()).filter(|i| {
      let mapping = &self.entries[*i].mapping;
      same_elements(&written_modifiers(mapping), modifiers) && match mapping {
        Mapping::Single(single) => single.from.key == key,
        Mapping::RepeatOnlySingle(single) => single.from.key == key,
        Mapping::Alias(alias) => alias.from.keys.last() == Some(&key),
        Mapping::Row(row) => row_letter(row, key).is_some()
      }
    }).collect()
  }

  /// Of these, the one that decides what the key does.
  fn find_main_entry(&self, modifiers: &[Modifier], key: KeyCode) -> Option<usize> {
    let own = self.own_entries(modifiers, key);
    let has_code = |i: &&usize| !matches!(self.entries[**i].mapping, Mapping::RepeatOnlySingle(_));
    own.iter().rev().find(has_code).or(own.last()).copied()
  }

  /// The code of a key in the form that `parse_code` accepts.
  pub fn code_text(&self, modifiers: &[Modifier], key: KeyCode) -> String {
    let entry = match self.cell(modifiers, key) {
      Cell::Mapped { entry, .. } => entry,
      _ => return String::new()
    };
    match &self.entries[entry].mapping {
      Mapping::Alias(alias) => {
        alias.to.initial.iter().map(key_name).chain(Some(alias.to.terminal.clone())).collect::<Vec<_>>().join(" ")
      },
      Mapping::Single(single) => {
        single.to_before.iter().chain(Some(&single.to)).map(|step| format_code(step, modifiers))
          .collect::<Vec<_>>().join(&format!(" {} ", DIVIDER))
      },
      Mapping::Row(row) => match row_letter(row, key) {
        Some(ch) => format_code(&letter_to_keys(&row.to.initial, ch, &row.from.modifiers), modifiers),
        None => String::new()
      },
      Mapping::RepeatOnlySingle(_) => String::new()
    }
  }

  /// Returns the new layout and notes about anything else that was changed.
  pub fn set(&self, modifiers: &[Modifier], key: KeyCode, code: &Code) -> Result<(EditableLayout, Vec<String>), String> {
    let mut entries = self.entries.clone();
    let mut notes = vec![];

    let mut single = f::SingleMapping {
      from: f::SingleFromKeys { modifiers: modifiers.to_vec(), key },
      to_before: vec![],
      to: f::SingleToKeys { initial: vec![], terminal: f::SingleTerminalToKey::Null },
      repeat: f::SingleRepeat::Normal,
      absorbing: f::Absorbing::default(),
      requires_fresh: vec![]
    };
    let main = self.find_main_entry(modifiers, key)
      .filter(|i| !matches!(entries[*i].mapping, Mapping::RepeatOnlySingle(_)));

    // Keep the other options of the mapping that is replaced
    match main.map(|i| &self.entries[i].mapping) {
      Some(Mapping::Single(old)) => single = old.clone(),
      Some(Mapping::Row(row)) => {
        single.from.modifiers = row.from.modifiers.clone();
        single.absorbing = row.absorbing.clone();
        single.requires_fresh = row.requires_fresh.clone();
        single.repeat = match &row.repeat {
          f::RowRepeat::Normal => f::SingleRepeat::Normal,
          f::RowRepeat::Disabled => f::SingleRepeat::Disabled,
          f::RowRepeat::Special { keys, delay_ms, interval_ms } => {
            match row_position(row, key).and_then(|i| keys.terminal.chars().nth(i)).filter(|ch| *ch != ' ') {
              None => f::SingleRepeat::Normal,
              Some(ch) => f::SingleRepeat::Special {
                keys: letter_to_keys(&keys.initial, ch, modifiers),
                delay_ms: *delay_ms,
                interval_ms: *interval_ms
              }
            }
          }
        };
      },
      _ => ()
    }

    let new = match code {
      Code::Alias(name) => {
        let mut keys = vec![];
        for modifier in modifiers {
          match modifier {
            Modifier::Key(k) => keys.push(*k),
            Modifier::Alias(_) => return Err(format!("Only real keys can be combined into {}, not other @ names.", name))
          }
        }
        keys.push(key);
        Mapping::Alias(f::AliasMapping {
          from: f::AliasFromKeys { keys },
          to: f::AliasToKeys { initial: vec![], terminal: name.clone() }
        })
      },
      Code::Keys(to) => {
        single.to_before = vec![];
        single.to = to.clone();
        Mapping::Single(single)
      },
      Code::Sequence(steps) => {
        let (last, before) = steps.split_last().ok_or("A key is missing")?;
        single.to_before = before.to_vec();
        single.to = last.clone();
        Mapping::Single(single)
      }
    };

    let position = match main {
      Some(i) => {
        if let Mapping::Row(row) = &self.entries[i].mapping {
          let letter = match code {
            Code::Keys(to) => find_letter(row, to),
            Code::Alias(_) | Code::Sequence(_) => None
          };
          match letter {
            Some(ch) => {
              let mapping = Mapping::Row(with_letter(row, key, ch));
              replace(&mut entries, i, mapping);
            },
            None => {
              let blanked = with_letter(row, key, ' ');
              insert(&mut entries, i + 1, new);
              if blanked.to.terminal.trim().is_empty() {
                entries.remove(i);
              }
              else {
                replace(&mut entries, i, Mapping::Row(blanked));
              }
            }
          }
        }
        else {
          replace(&mut entries, i, new);
        }
        None
      },
      None => {
        // Next to its siblings, but after anything it has to override
        let combinations = self.combinations(modifiers);
        let overridden = self.layout.mappings.iter().zip(&self.sources).filter(|(m, _)| match m.from.split_last() {
          Some((k, held)) => *k == key && combinations.iter().any(|c| same_elements(c, held)),
          None => false
        }).map(|(_, source)| *source);
        let position = (0 .. entries.len())
          .filter(|i| same_elements(&written_modifiers(&entries[*i].mapping), modifiers))
          .chain(overridden)
          .max().map(|i| i + 1).unwrap_or(entries.len());
        insert(&mut entries, position, new);
        Some(position)
      }
    };

    if let Some(position) = position {
      for modifier in modifiers {
        if let Modifier::Key(k) = modifier {
          let is_used = self.entries.iter().any(|e| written_modifiers(&e.mapping).contains(modifier));
          if !is_modifier(k) && !is_used && !self.is_mapped_alone(*k) {
            insert(&mut entries, position, Mapping::Single(f::SingleMapping {
              from: f::SingleFromKeys { modifiers: vec![], key: *k },
              to_before: vec![],
              to: f::SingleToKeys { initial: vec![], terminal: f::SingleTerminalToKey::Null },
              repeat: f::SingleRepeat::Normal,
              absorbing: f::Absorbing::default(),
              requires_fresh: vec![]
            }));
            notes.push(format!("{} alone now does nothing, so that it works as a modifier.", key_name(k)));
          }
        }
      }
    }

    for (name, keys) in STANDARD_ALIASES.iter().rev() {
      // Another key that becomes @shift should not replace the shift keys
      let is_added = *code == Code::Alias(name.to_string()) && !keys.contains(&key);
      let is_offered = self.aliases().iter().any(|(n, _)| n == name) && !self.defines_alias(name);
      if is_offered && (is_added || modifiers.contains(&Modifier::Alias(name.to_string()))) {
        for k in keys.iter().rev() {
          insert(&mut entries, 0, Mapping::Alias(f::AliasMapping {
            from: f::AliasFromKeys { keys: vec![*k] },
            to: f::AliasToKeys { initial: vec![], terminal: name.to_string() }
          }));
        }
      }
    }

    Ok((self.with_entries(entries)?, notes))
  }

  /// Removes the mappings written for exactly these modifiers and this key.
  /// Returns `None` if there are none.
  pub fn clear(&self, modifiers: &[Modifier], key: KeyCode) -> Result<Option<EditableLayout>, String> {
    let own = self.own_entries(modifiers, key);
    if own.is_empty() {
      return Ok(None);
    }
    let mut entries = self.entries.clone();
    for i in own.into_iter().rev() {
      if let Mapping::Row(row) = &self.entries[i].mapping {
        let blanked = with_letter(row, key, ' ');
        if !blanked.to.terminal.trim().is_empty() {
          replace(&mut entries, i, Mapping::Row(blanked));
          continue;
        }
      }
      entries.remove(i);
    }
    self.with_entries(entries).map(Some)
  }

  fn with_entries(&self, entries: Vec<Entry>) -> Result<EditableLayout, String> {
    let defined: Vec<&String> = entries.iter().filter_map(|e| match &e.mapping {
      Mapping::Alias(alias) => Some(&alias.to.terminal),
      _ => None
    }).collect();
    for entry in &entries {
      for name in mapping_all_used_aliases(&entry.mapping) {
        if !defined.contains(&&name) {
          return Err(format!("Other mappings still use {}, and this is the only key for it.", name));
        }
      }
    }
    let after = if self.entries.is_empty() && !self.after.starts_with(char::is_whitespace) {
      format!("\n  {}", self.after)
    } else {
      self.after.clone()
    };
    // Loading the text again makes sure that what is saved can be used
    EditableLayout::parse(&render(&self.before, &entries, &after))
  }
}

fn render(before: &str, entries: &[Entry], after: &str) -> String {
  let texts: Vec<&str> = entries.iter().map(|e| e.text.as_str()).collect();
  format!("{}{}{}", before, texts.join(","), after)
}

/// Splits the inside of a JSON array at its commas. It must be valid.
fn split_elements(text: &str) -> Vec<String> {
  let mut res = vec![];
  let mut start = 0;
  let mut depth = 0;
  let mut in_string = false;
  let mut escaped = false;
  for (i, ch) in text.char_indices() {
    if in_string {
      match ch {
        _ if escaped => escaped = false,
        '\\' => escaped = true,
        '"' => in_string = false,
        _ => ()
      }
      continue;
    }
    match ch {
      '"' => in_string = true,
      '[' | '{' => depth += 1,
      ']' | '}' => depth -= 1,
      ',' if depth == 0 => {
        res.push(text[start .. i].to_string());
        start = i + 1;
      },
      _ => ()
    }
  }
  res.push(text[start ..].to_string());
  res
}

fn replace(entries: &mut [Entry], i: usize, mapping: Mapping) {
  let old = &entries[i].text;
  let space = &old[.. old.len() - old.trim_start().len()];
  entries[i] = Entry { text: format!("{}{}", space, mapping_text(&mapping)), mapping };
}

fn insert(entries: &mut Vec<Entry>, i: usize, mapping: Mapping) {
  let space = match entries.get(i.saturating_sub(1)) {
    None => "\n    ".to_string(),
    Some(neighbor) => {
      let space = &neighbor.text[.. neighbor.text.len() - neighbor.text.trim_start().len()];
      // Leave out any blank lines
      match space.rfind('\n') {
        Some(line) => space[line ..].to_string(),
        None => " ".to_string()
      }
    }
  };
  entries.insert(i, Entry { text: format!("{}{}", space, mapping_text(&mapping)), mapping });
}

/// Formats like the builtin layouts.
fn mapping_text(mapping: &Mapping) -> String {
  match format_mapping(mapping) {
    Value::Object(fields) => format!("{{ {} }}", fields_text(&fields)),
    value => value_text(&value)
  }
}

fn value_text(value: &Value) -> String {
  match value {
    Value::Object(fields) => format!("{{{}}}", fields_text(fields)),
    Value::Array(elems) => format!("[{}]", elems.iter().map(value_text).collect::<Vec<_>>().join(", ")),
    _ => value.to_string()
  }
}

fn fields_text(fields: &serde_json::Map<String, Value>) -> String {
  const ORDER: [&str; 9] = [
    "from", "to", "absorbing", "repeat", "requires_fresh", "modifiers", "keys", "delay_ms", "interval_ms"
  ];
  let mut fields: Vec<(&String, &Value)> = fields.iter().collect();
  fields.sort_by_key(|(name, _)| ORDER.iter().position(|o| o == name).unwrap_or(ORDER.len()));
  fields.iter().map(|(name, value)| format!("\"{}\": {}", name, value_text(value))).collect::<Vec<_>>().join(", ")
}

fn written_modifiers(mapping: &Mapping) -> Vec<Modifier> {
  match mapping {
    Mapping::Single(single) => single.from.modifiers.clone(),
    Mapping::RepeatOnlySingle(single) => single.from.modifiers.clone(),
    Mapping::Row(row) => row.from.modifiers.clone(),
    Mapping::Alias(alias) => {
      alias.from.keys[.. alias.from.keys.len() - 1].iter().map(|k| Modifier::Key(*k)).collect()
    }
  }
}

fn row_position(row: &f::RowMapping, key: KeyCode) -> Option<usize> {
  US_KEYBOARD_LAYOUT[&row.from.row].iter().position(|k| *k == key)
}

/// The letter that a row mapping has for a key. A space means no mapping.
fn row_letter(row: &f::RowMapping, key: KeyCode) -> Option<char> {
  row_position(row, key).and_then(|i| row.to.terminal.chars().nth(i)).filter(|ch| *ch != ' ')
}

fn with_letter(row: &f::RowMapping, key: KeyCode, ch: char) -> f::RowMapping {
  let mut letters: Vec<char> = row.to.terminal.chars().collect();
  if let Some(i) = row_position(row, key) {
    letters[i] = ch;
  }
  // A special repeat must not have more letters than `to`
  if !matches!(row.repeat, f::RowRepeat::Special { .. }) {
    while letters.last() == Some(&' ') {
      letters.pop();
    }
  }
  let mut res = row.clone();
  res.to.terminal = letters.into_iter().collect();
  res
}

/// The letter that makes a row mapping produce `to`, if there is one.
fn find_letter(row: &f::RowMapping, to: &f::SingleToKeys) -> Option<char> {
  let key = match to.terminal {
    f::SingleTerminalToKey::Physical(key) => key,
    f::SingleTerminalToKey::Null => return None
  };
  let has_shift = match to.initial.strip_prefix(&row.to.initial[..])? {
    [] => false,
    [shift] if *shift == find_modifier(&row.from.modifiers, LEFTSHIFT) => true,
    _ => return None
  };
  KEY_CHARS.get(&(has_shift, key)).copied()
}

fn letter_to_keys(initial: &[Modifier], ch: char, held: &[Modifier]) -> f::SingleToKeys {
  let mut initial = initial.to_vec();
  let sink = &CHAR_ACCESS_MAP[&ch];
  if sink.sh {
    initial.push(find_modifier(held, LEFTSHIFT));
  }
  f::SingleToKeys { initial, terminal: f::SingleTerminalToKey::Physical(sink.k) }
}

/// If one of the held modifiers already is e.g. a shift, use that one, so that
/// it doesn't have to be released to press the other.
fn find_modifier(held: &[Modifier], key: KeyCode) -> Modifier {
  let standard = STANDARD_ALIASES.iter().find(|(_, keys)| keys.contains(&key)).map(|(name, _)| *name);
  held.iter().find(|m| match m {
    Modifier::Key(k) => either_side(*k) == key,
    Modifier::Alias(name) => Some(name.as_str()) == standard
  }).cloned().unwrap_or(Modifier::Key(key))
}

fn describe_keys(to: &[KeyCode]) -> Action {
  let (modifiers, keys): (Vec<KeyCode>, Vec<KeyCode>) = to.iter().partition(|k| is_modifier(k));
  let mut modifiers: Vec<KeyCode> = modifiers.into_iter().map(either_side).collect();
  modifiers.sort();
  modifiers.dedup();
  Action::Keys { modifiers, keys }
}

fn format_code(to: &f::SingleToKeys, held: &[Modifier]) -> String {
  let key = match to.terminal {
    f::SingleTerminalToKey::Null => return "none".to_string(),
    f::SingleTerminalToKey::Physical(key) => key
  };
  let ch = match &to.initial[..] {
    [] => KEY_CHARS.get(&(false, key)),
    [m] if *m == find_modifier(held, LEFTSHIFT) => KEY_CHARS.get(&(true, key)),
    _ => None
  };
  match ch {
    Some(ch) => ch.to_string(),
    None => describe_code(&Code::Keys(to.clone()))
  }
}

/// Spells out all the keys.
pub fn describe_code(code: &Code) -> String {
  match code {
    Code::Alias(name) => name.clone(),
    Code::Keys(to) => describe_combination(to),
    Code::Sequence(steps) => steps.iter().map(describe_combination).collect::<Vec<_>>().join(", then ")
  }
}

fn describe_combination(to: &f::SingleToKeys) -> String {
  match to.terminal {
    f::SingleTerminalToKey::Null => "none".to_string(),
    f::SingleTerminalToKey::Physical(key) => {
      to.initial.iter().map(modifier_name).chain(Some(key_name(&key))).collect::<Vec<_>>().join(" ")
    }
  }
}

pub fn modifier_name(modifier: &Modifier) -> String {
  match modifier {
    Modifier::Key(k) => key_name(k),
    Modifier::Alias(name) => name.clone()
  }
}

/// Reads a code such as `a`, `<`, `ctrl left`, `none` or `@symbol`, for a key
/// pressed with `held`. A letter on its own can be upper case, but `Ctrl C`
/// means the same as `ctrl c`. `→` separates the steps of a sequence.
pub fn parse_code(text: &str, held: &[Modifier]) -> Result<Code, String> {
  parse_code_keys(&split_code(text), held)
}

/// Like `parse_code`, for a code that is already split into keys.
pub fn parse_code_keys<S: AsRef<str>>(keys: &[S], held: &[Modifier]) -> Result<Code, String> {
  let steps: Vec<&[S]> = keys.split(|k| k.as_ref() == DIVIDER).collect();
  match steps[..] {
    [step] => parse_combination(step, held),
    _ => Ok(Code::Sequence(steps.into_iter().map(|step| parse_step(step, held)).collect::<Result<_, String>>()?))
  }
}

/// Reads one step of a sequence.
pub fn parse_step<S: AsRef<str>>(keys: &[S], held: &[Modifier]) -> Result<f::SingleToKeys, String> {
  match parse_combination(keys, held)? {
    Code::Keys(to) if to.terminal != f::SingleTerminalToKey::Null => Ok(to),
    code => Err(format!("{} can't be part of a sequence", describe_code(&code)))
  }
}

fn parse_combination<S: AsRef<str>>(keys: &[S], held: &[Modifier]) -> Result<Code, String> {
  let keys: Vec<&str> = keys.iter().map(|k| match k.as_ref() {
    " " => "space",
    key => key.trim()
  }).collect();
  if keys.is_empty() || keys.contains(&"") {
    return Err("A key is missing".to_string());
  }
  if keys.len() == 1 && (keys[0].eq_ignore_ascii_case("none") || keys[0] == "[]") {
    return Ok(Code::Keys(f::SingleToKeys { initial: vec![], terminal: f::SingleTerminalToKey::Null }));
  }

  let last = keys[keys.len() - 1];
  let initial = &keys[.. keys.len() - 1];
  if initial.is_empty() {
    if last.starts_with('@') && last != "@" {
      check_alias_name(last)?;
      return Ok(Code::Alias(last.to_string()));
    }
    let mut chars = last.chars();
    if let (Some(ch), None) = (chars.next(), chars.next()) {
      return if CHAR_ACCESS_MAP.contains_key(&ch) {
        Ok(Code::Keys(letter_to_keys(&[], ch, held)))
      } else {
        Err(format!("No key on a US keyboard types {}", ch))
      };
    }
  }

  let mut modifiers = vec![];
  for name in initial.iter().copied() {
    let modifier = if name.starts_with('@') {
      let alias = Modifier::Alias(name.to_string());
      if !held.contains(&alias) {
        return Err(explain_alias_use(name, held));
      }
      alias
    } else {
      match name.to_lowercase().as_str() {
        "shift" => find_modifier(held, LEFTSHIFT),
        "ctrl" | "control" => find_modifier(held, LEFTCTRL),
        _ => {
          let keys = parse_key(name)?;
          if keys.0 {
            return Err(format!("{} needs shift, so it can only come last", name));
          }
          Modifier::Key(keys.1)
        }
      }
    };
    if !modifiers.contains(&modifier) {
      modifiers.push(modifier);
    }
  }

  if last.starts_with('@') && last != "@" {
    return Err(if held.contains(&Modifier::Alias(last.to_string())) {
      format!("{} can't come last", last)
    } else {
      explain_alias_use(last, held)
    });
  }
  let (needs_shift, key) = parse_key(last)?;
  let shift = find_modifier(held, LEFTSHIFT);
  let has_shift = modifiers.iter().any(|m| *m == shift || matches!(m, Modifier::Key(LEFTSHIFT) | Modifier::Key(RIGHTSHIFT)));
  if needs_shift && !has_shift {
    modifiers.push(shift);
  }
  if modifiers.contains(&Modifier::Key(key)) {
    return Err(format!("{} is there twice", key_name(&key)));
  }
  Ok(Code::Keys(f::SingleToKeys { initial: modifiers, terminal: f::SingleTerminalToKey::Physical(key) }))
}

/// Why an alias that is not held can't be combined with other keys.
fn explain_alias_use(name: &str, held: &[Modifier]) -> String {
  let mut res = format!("{0} can only be used as a modifier in a layer selected by {0}.", name);
  // An alias can only be made from real keys
  if held.iter().all(|m| matches!(m, Modifier::Key(_))) {
    let plain = name.trim_start_matches('@');
    let article = if plain.to_lowercase().starts_with(&['a', 'e', 'i', 'o', 'u'][..]) { "an" } else { "a" };
    res.push_str(&format!(" Leave {} by itself to turn this into {} {} key.", name, article, plain));
  }
  res
}

/// Splits a code into keys, which are separated by spaces. Any other character
/// would be confused with the key that types it.
pub fn split_code(text: &str) -> Vec<String> {
  match text.trim() {
    // A single space stands for the space bar
    "" => vec![text.to_string()],
    text => text.split_whitespace().map(|k| k.to_string()).collect()
  }
}

pub fn check_alias_name(name: &str) -> Result<(), String> {
  if name.len() > 1 && name[1 ..].chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
    Ok(())
  } else {
    Err("After the @, give a name of letters and digits".to_string())
  }
}

/// Names that people may expect, besides the ones in the JSON format.
pub const OTHER_NAMES: [(&str, KeyCode); 19] = [
  ("shift", LEFTSHIFT),
  ("ctrl", LEFTCTRL),
  ("control", LEFTCTRL),
  ("alt", LEFTALT),
  ("altgr", RIGHTALT),
  ("ralt", RIGHTALT),
  ("meta", LEFTMETA),
  ("super", LEFTMETA),
  ("win", LEFTMETA),
  ("escape", ESC),
  ("return", ENTER),
  ("caps", CAPSLOCK),
  ("bksp", BACKSPACE),
  ("del", DELETE),
  ("ins", INSERT),
  ("pgup", PAGEUP),
  ("pgdn", PAGEDOWN),
  ("prtsc", SYSRQ),
  ("printscreen", SYSRQ)
];

/// Whether shift is needed, and the key.
fn parse_key(name: &str) -> Result<(bool, KeyCode), String> {
  let name = name.trim();
  let lower = name.to_lowercase();
  if lower.chars().count() == 1 {
    return CHAR_ACCESS_MAP.get(&lower.chars().next().unwrap())
      .map(|sink| (sink.sh, sink.k))
      .ok_or_else(|| format!("No key on a US keyboard types {}", name));
  }
  if let Some((_, key)) = OTHER_NAMES.iter().find(|(other, _)| *other == lower) {
    return Ok((false, *key));
  }
  parse_key_code(&name.to_uppercase()).map(|k| (false, k)).map_err(|_| format!("There is no key named {}", name))
}

/// Reads the name of a modifier or of a physical key.
pub fn parse_modifier_name(text: &str) -> Result<Modifier, String> {
  let text = text.trim();
  if text.starts_with('@') {
    check_alias_name(text)?;
    return Ok(Modifier::Alias(text.to_string()));
  }
  match parse_key(text)? {
    (false, key) => Ok(Modifier::Key(key)),
    (true, _) => Err(format!("{} is not the name of a key", text))
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::default_fancy_layouts::DEFAULT_LAYOUTS;
  use crate::events::Event::{self, Pressed as P, Released as R};

  fn mods(names: &[&str]) -> Vec<Modifier> {
    names.iter().map(|n| parse_modifier_name(n).unwrap()).collect()
  }

  fn load(name: &str) -> EditableLayout {
    EditableLayout::parse(DEFAULT_LAYOUTS[name]).unwrap()
  }

  fn set(layout: &EditableLayout, modifiers: &[&str], key: KeyCode, code: &str) -> EditableLayout {
    let modifiers = mods(modifiers);
    layout.set(&modifiers, key, &parse_code(code, &modifiers).unwrap()).unwrap().0
  }

  fn clear(layout: &EditableLayout, modifiers: &[&str], key: KeyCode) -> EditableLayout {
    layout.clear(&mods(modifiers), key).unwrap().unwrap()
  }

  /// The lines that were removed and added.
  fn diff(before: &EditableLayout, after: &EditableLayout) -> (Vec<String>, Vec<String>) {
    let (before, after) = (before.text(), after.text());
    let lines = |a: &str, b: &str| -> Vec<String> {
      let b: Vec<&str> = b.lines().map(|l| l.trim_end_matches(',')).collect();
      a.lines().map(|l| l.trim_end_matches(',')).filter(|l| !b.contains(l)).map(|l| l.trim().to_string()).collect()
    };
    (lines(&before, &after), lines(&after, &before))
  }

  fn run(layout: &EditableLayout, input: &[Event]) -> Vec<Event> {
    let mut mapper = crate::key_transforms::Mapper::for_layout(&layout.layout);
    input.iter().flat_map(|ev| mapper.step(ev.clone()).events).collect()
  }

  #[test]
  fn keeps_the_text_of_unchanged_mappings() {
    for json in DEFAULT_LAYOUTS.values() {
      assert_eq!(EditableLayout::parse(json).unwrap().text(), *json);
    }
    let source = "{ \"mappings\" :[\n\n  {\"to\":\"B\",  \"from\":[ \"A\" ]},\n\n\t{ \"from\": {\"row\": \"Q\"}, \"to\": {\"letters\": \",]}\\\"[\"} }\n ] }\n";
    let layout = EditableLayout::parse(source).unwrap();
    assert_eq!(layout.text(), source);
    assert_eq!(set(&layout, &[], F1, "f2").text(),
      source.replace("\n ] }", ",\n\t{ \"from\": \"F1\", \"to\": \"F2\" }\n ] }"));
    // An insertion before the end leaves the rest alone
    let changed = clear(&layout, &[], A);
    assert_eq!(changed.text(), source.replace("\n\n  {\"to\":\"B\",  \"from\":[ \"A\" ]},", ""));
  }

  #[test]
  fn starts_from_nothing() {
    let layout = EditableLayout::parse("{\"mappings\":[]}").unwrap();
    assert_eq!(set(&layout, &[], A, "b").text(), "{\"mappings\":[\n    { \"from\": \"A\", \"to\": \"B\" }\n  ]}");
    let layout = EditableLayout::parse(EMPTY_LAYOUT).unwrap();
    let changed = set(&layout, &["@shift"], A, "?");
    assert_eq!(changed.text(), r#"{
  "mappings": [
    { "from": "LEFTSHIFT", "to": "@shift" },
    { "from": "RIGHTSHIFT", "to": "@shift" },
    { "from": ["@shift", "A"], "to": ["@shift", "SLASH"] }
  ]
}
"#);
    assert_eq!(run(&changed, &[P(RIGHTSHIFT), P(A), R(A)]), vec![P(RIGHTSHIFT), P(SLASH), R(SLASH)]);
    assert_eq!(clear(&changed, &["@shift"], A).layers().len(), 1);
    assert_eq!(changed.aliases(), layout.aliases());
  }

  #[test]
  fn edits_rows_in_place() {
    let layout = load("super-dvorak");
    let changed = set(&layout, &["@shift"], A, "Z");
    assert_eq!(diff(&layout, &changed).1, vec![
      r#"{ "from": ["@shift", {"row": "A"}], "to": {"letters": "ZOEUIDHTNS@"}, "absorbing": "@shift", "repeat": "Disabled" }"#
    ]);
    // The letters in this row are typed with right alt
    let changed = set(&layout, &["@shift", "@symbol"], A, "altgr z");
    assert_eq!(diff(&layout, &changed).1, vec![
      r#"{ "from": ["@shift", "@symbol", {"row": "A"}], "to": ["RIGHTALT", {"letters": "zoeuidhtns-"}], "absorbing": "@shift", "repeat": "Disabled" }"#
    ]);
  }

  #[test]
  fn splits_a_row_if_the_code_is_not_a_letter() {
    let layout = load("super-dvorak");
    let changed = set(&layout, &["@shift"], S, "ctrl left");
    // The other options stay
    assert_eq!(diff(&layout, &changed).1, vec![
      r#"{ "from": ["@shift", {"row": "A"}], "to": {"letters": "A EUIDHTNS@"}, "absorbing": "@shift", "repeat": "Disabled" }"#,
      r#"{ "from": ["@shift", "S"], "to": ["LEFTCTRL", "LEFT"], "absorbing": "@shift", "repeat": "Disabled" }"#
    ]);
    assert!(run(&changed, &[P(LEFTSHIFT), P(S)]).ends_with(&[P(LEFTCTRL), P(LEFT), R(LEFT)]));
  }

  #[test]
  fn splitting_a_row_keeps_a_special_repeat() {
    let layout = EditableLayout::parse(r#"{ "mappings": [
      { "from": {"row": "A"}, "to": {"letters": "ab"}, "repeat": {"Special": {"keys": {"letters": "XY"}, "delay_ms": 1, "interval_ms": 2}} }
    ] }"#).unwrap();
    let changed = set(&layout, &[], S, "esc");
    assert_eq!(changed.entry_text(0), r#"{ "from": {"row": "A"}, "to": {"letters": "a "}, "repeat": {"Special": {"keys": {"letters": "XY"}, "delay_ms": 1, "interval_ms": 2}} }"#);
    assert_eq!(changed.entry_text(1), r#"{ "from": "S", "to": "ESC", "repeat": {"Special": {"keys": ["LEFTSHIFT", "Y"], "delay_ms": 1, "interval_ms": 2}} }"#);
  }

  #[test]
  fn clears_every_mapping_of_a_key() {
    let layout = load("super-dvorak");
    // A letter of a row, and a mapping that only sets the repeat
    let changed = clear(&layout, &[], J);
    assert_eq!(changed.cell(&[], J), Cell::Empty);
    assert_eq!(run(&changed, &[P(J)]), vec![P(J)]);
    assert_eq!(diff(&layout, &changed).0.len(), 2);

    // The last letter takes the mapping with it
    let layout = EditableLayout::parse(r#"{ "mappings": [{ "from": {"row": "A"}, "to": {"letters": " x"} }] }"#).unwrap();
    assert_eq!(clear(&layout, &[], S).entries.len(), 0);
    assert!(layout.clear(&[], A).unwrap().is_none());
  }

  #[test]
  fn cells_agree_with_the_mapper() {
    for name in DEFAULT_LAYOUTS.keys() {
      let layout = load(name);
      let mut num_checked = 0;
      for modifiers in layout.layers() {
        for key in layout.mapped_keys() {
          if let Cell::Mapped { action: Action::Keys { keys, .. }, exceptions, is_inherited, .. } = layout.cell(&modifiers, key) {
            assert!(exceptions.is_empty() && !is_inherited);
            for combination in layout.combinations(&modifiers) {
              let mut input: Vec<Event> = combination.iter().map(|k| P(*k)).collect();
              let before = run(&layout, &input);
              input.push(P(key));
              let pressed: Vec<KeyCode> = run(&layout, &input)[before.len() ..].iter().filter_map(|ev| match ev {
                P(k) if !is_modifier(k) => Some(*k),
                _ => None
              }).collect();
              assert_eq!(pressed, keys, "{}: {:?} {:?}", name, combination, key);
              num_checked += 1;
            }
          }
        }
      }
      assert!(num_checked > 0);
    }
  }

  #[test]
  fn tells_apart_an_alias_and_its_keys() {
    let layout = EditableLayout::parse(r#"{ "mappings": [
      { "from": "LEFTSHIFT", "to": "@shift" },
      { "from": "RIGHTSHIFT", "to": "@shift" },
      { "from": ["@shift", "A"], "to": "B" }
    ] }"#).unwrap();
    assert!(matches!(layout.cell(&mods(&["LEFTSHIFT"]), A), Cell::Mapped { is_inherited: true, .. }));
    assert!(layout.clear(&mods(&["LEFTSHIFT"]), A).unwrap().is_none());

    let changed = set(&layout, &["LEFTSHIFT"], A, "c");
    assert_eq!(run(&changed, &[P(LEFTSHIFT), P(A)]).last(), Some(&P(C)));
    assert_eq!(run(&changed, &[P(RIGHTSHIFT), P(A)]).last(), Some(&P(B)));
    match changed.cell(&mods(&["@shift"]), A) {
      Cell::Mapped { exceptions, .. } => assert_eq!(exceptions, vec![vec![LEFTSHIFT]]),
      cell => panic!("{:?}", cell)
    }
  }

  #[test]
  fn a_new_mapping_overrides_inherited_ones() {
    let layout = EditableLayout::parse(r#"{ "mappings": [
      { "from": ["CAPSLOCK", "Q"], "to": "ESC" },
      { "from": "CAPSLOCK", "to": "@x" },
      { "from": ["@x", "A"], "to": "B" },
      { "from": "F1", "to": "F2" }
    ] }"#).unwrap();
    let changed = set(&layout, &["CAPSLOCK"], A, "c");
    assert_eq!(run(&changed, &[P(CAPSLOCK), P(A)]).last(), Some(&P(C)));
    assert_eq!(changed.entry_text(3), r#"{ "from": ["CAPSLOCK", "A"], "to": "C" }"#);
  }

  #[test]
  fn turns_off_the_key_used_as_a_modifier() {
    let empty = EditableLayout::parse(EMPTY_LAYOUT).unwrap();
    let modifiers = mods(&["TAB"]);
    let (layout, notes) = empty.set(&modifiers, J, &parse_code("left", &modifiers).unwrap()).unwrap();
    assert_eq!(notes.len(), 1);
    assert_eq!(run(&layout, &[P(TAB), P(J)]), vec![P(LEFT)]);
    // Only the first time
    let layout = clear(&layout, &[], TAB);
    assert_eq!(set(&layout, &["TAB"], K, "down").cell(&[], TAB), Cell::Empty);
    // Real modifiers keep working
    assert_eq!(set(&empty, &["LEFTALT"], J, "left").entries.len(), 1);
  }

  #[test]
  fn another_key_can_join_a_standard_alias() {
    let empty = EditableLayout::parse(EMPTY_LAYOUT).unwrap();
    let layout = set(&set(&empty, &[], CAPSLOCK, "@shift"), &["@shift"], A, "b");
    for shift in [CAPSLOCK, LEFTSHIFT, RIGHTSHIFT] {
      assert_eq!(run(&layout, &[P(shift), P(A)]).last(), Some(&P(B)), "{:?}", shift);
    }
  }

  #[test]
  fn explains_where_an_alias_can_be_used() {
    let error = |text: &str, held: &[&str]| parse_code(text, &mods(held)).unwrap_err();
    let expected = "@shift can only be used as a modifier in a layer selected by @shift. Leave @shift by itself to turn this into a shift key.";
    assert_eq!(error("@shift a", &[]), expected);
    assert_eq!(error("a @shift", &["CAPSLOCK"]), expected);
    assert!(error("@alt a", &[]).ends_with("into an alt key."));
    // By itself, it is not possible here either
    assert_eq!(error("@shift a", &["@ctrl"]), "@shift can only be used as a modifier in a layer selected by @shift.");
    assert_eq!(error("a @shift", &["@shift"]), "@shift can't come last");
  }

  #[test]
  fn reads_codes() {
    let read = |text: &str, held: &[&str]| parse_code(text, &mods(held)).map(|c| describe_code(&c));
    for (text, expected) in [
      ("a", "A"), ("A", "LEFTSHIFT A"), ("<", "LEFTSHIFT COMMA"), ("+", "LEFTSHIFT EQUAL"), (" ", "SPACE"),
      ("1", "1"), ("@", "LEFTSHIFT 2"), ("ctrl @", "LEFTCTRL LEFTSHIFT 2"), ("left", "LEFT"), ("Ctrl C", "LEFTCTRL C"), ("ctrl shift left", "LEFTCTRL LEFTSHIFT LEFT"),
      ("ctrl +", "LEFTCTRL LEFTSHIFT EQUAL"), ("ctrl shift :", "LEFTCTRL LEFTSHIFT SEMICOLON"), ("shift", "LEFTSHIFT"),
      ("none", "none"), ("@symbol", "@symbol"), ("f13", "F13")
    ] {
      assert_eq!(read(text, &[]).unwrap(), expected, "{}", text);
    }
    assert_eq!(read("?", &["@shift"]).unwrap(), "@shift SLASH");
    assert_eq!(read("?", &["RIGHTSHIFT"]).unwrap(), "RIGHTSHIFT SLASH");
    assert_eq!(read("@shift tab", &["@shift"]).unwrap(), "@shift TAB");
    for text in ["", "ctrl+left", "+ a", "nope", "é", "@a b", "@shift a", "a @b", "a a"] {
      assert!(read(text, &[]).is_err(), "{}", text);
    }
  }
}
