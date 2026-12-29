
// vim: shiftwidth=2
 
use serde::{Deserialize, Serialize};
pub use crate::key_codes::KeyCode; 
use std::default::Default;
pub use crate::events::Event;
pub use Event::Pressed;
pub use Event::Released;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(from = "MappingFields", into = "MappingFields")]
pub struct Mapping {
  pub from: Vec<KeyCode>,
  /// Combinations to tap, one after another, before pressing `to`. In JSON,
  /// these and `to` together are the `sequence`.
  pub to_before: Vec<Vec<KeyCode>>,
  pub to: Vec<KeyCode>,
  pub repeat: Repeat,
  pub absorbing: Vec<KeyCode>,
  /// Keys that, if pressed immediately after this mapping, are exempt from
  /// `absorbing` (the absorbed keys still count as held for them).
  pub absorbing_except_next: Vec<KeyCode>,
  /// Modifiers that must be "fresh" for this mapping to apply: no key other
  /// than this mapping's own `from` keys may have been pressed since the
  /// modifier went down. Otherwise the mapping is skipped as if the modifier
  /// were not held.
  pub requires_fresh: Vec<KeyCode>
}

/// How `Mapping` is written in JSON.
#[derive(Serialize, Deserialize)]
struct MappingFields {
  from: Vec<KeyCode>,
  to: ToField,
  #[serde(default = "normal_repeat")]
  repeat: Repeat,
  #[serde(default = "Vec::new")]
  absorbing: Vec<KeyCode>,
  #[serde(default = "Vec::new", skip_serializing_if = "Vec::is_empty")]
  absorbing_except_next: Vec<KeyCode>,
  #[serde(default = "Vec::new", skip_serializing_if = "Vec::is_empty")]
  requires_fresh: Vec<KeyCode>
}

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum ToField {
  Combination(Vec<KeyCode>),
  Sequence { sequence: Vec<Vec<KeyCode>> }
}

impl From<MappingFields> for Mapping {
  fn from(fields: MappingFields) -> Mapping {
    let (to_before, to) = match fields.to {
      ToField::Combination(to) => (vec![], to),
      ToField::Sequence { mut sequence } => {
        let to = sequence.pop().unwrap_or_default();
        (sequence, to)
      }
    };
    Mapping {
      from: fields.from,
      to_before,
      to,
      repeat: fields.repeat,
      absorbing: fields.absorbing,
      absorbing_except_next: fields.absorbing_except_next,
      requires_fresh: fields.requires_fresh
    }
  }
}

impl From<Mapping> for MappingFields {
  fn from(m: Mapping) -> MappingFields {
    let to = if m.to_before.is_empty() {
      ToField::Combination(m.to)
    }
    else {
      let mut sequence = m.to_before;
      sequence.push(m.to);
      ToField::Sequence { sequence }
    };
    MappingFields {
      from: m.from,
      to,
      repeat: m.repeat,
      absorbing: m.absorbing,
      absorbing_except_next: m.absorbing_except_next,
      requires_fresh: m.requires_fresh
    }
  }
}

impl Default for Mapping {
  fn default() -> Self {
    Mapping {
      from: vec![],
      to_before: vec![],
      to: vec![],
      repeat: Repeat::Normal,
      absorbing: vec![],
      absorbing_except_next: vec![],
      requires_fresh: vec![]
    }
  }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum Repeat {
  Normal,
  Disabled,
  Special {
    keys: Vec<KeyCode>,
    delay_ms: i32,
    interval_ms: i32
  }
}

pub fn normal_repeat() -> Repeat {
  Repeat::Normal
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Layout {
  pub mappings: Vec<Mapping>
}

