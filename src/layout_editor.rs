// vim: shiftwidth=2

//! The user interface of `edit-layout`.

use std::collections::BTreeMap;
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use crossterm::cursor::{Hide, MoveTo, Show};
use crossterm::event::{self, Event, KeyCode as Key, KeyEvent, KeyEventKind, KeyModifiers};
use crossterm::style::{Attribute, Print, SetAttribute};
use crossterm::terminal::{self, Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen};
use crossterm::{execute, queue};
use lazy_static::lazy_static;
use crate::fancy_keys::Modifier;
use crate::keys::KeyCode::{self, *};
use crate::char_production_map::CHAR_ACCESS_MAP;
use crate::layout_drawing::{is_modifier, key_name, label_action, short_name, Action, KEY_CHARS, ROWS};
use crate::layout_editing::{
  check_alias_name, describe_code, modifier_name, parse_code, parse_code_keys, parse_modifier_name, parse_step, split_code, Cell, Code,
  EditableLayout, DIVIDER, EMPTY_LAYOUT, OTHER_NAMES
};

const MIN_WIDTH: usize = 80;
const MIN_HEIGHT: usize = 24;
/// The least that the grid gets: four rows of keys, each with a border and two
/// lines of text
const MIN_GRID_HEIGHT: usize = 4*3 + 1;
/// The lines for the current mapping or the code being typed
const DETAILS_HEIGHT: usize = 3;

/// One row of keys, with their widths. `None` is a gap.
type Row = Vec<(Option<KeyCode>, usize)>;

const VIEW_NAMES: [&str; 6] = ["Letters", "F keys", "Navigation", "Numpad", "Space row", "Other"];
const OTHER_VIEW: usize = 5;

/// Linux has several keys with "menu" in the name, and the one on most
/// keyboards is not among them.
const MENU_NOTE: &str = "The typical menu key is called COMPOSE";
const MISLEADING_MENU_KEYS: [KeyCode; 2] = [MENU, CONTEXT_MENU];

lazy_static! {
  static ref VIEWS: [Vec<Row>; 5] = {
    let from_drawing = |rows: &[Vec<(KeyCode, usize)>]| -> Vec<Row> {
      rows.iter().map(|row| row.iter().map(|(k, width)| (Some(*k), *width)).collect()).collect()
    };
    let same_width = |width: usize, rows: &[&[Option<KeyCode>]]| -> Vec<Row> {
      rows.iter().map(|row| row.iter().map(|k| (*k, width)).collect()).collect()
    };
    [
      from_drawing(&ROWS[.. 4]),
      same_width(6, &[
        &[Some(ESC), Some(F1), Some(F2), Some(F3), Some(F4), Some(F5), Some(F6),
          Some(F7), Some(F8), Some(F9), Some(F10), Some(F11), Some(F12)]
      ]),
      same_width(11, &[
        &[Some(SYSRQ), Some(SCROLLLOCK), Some(PAUSE)],
        &[Some(INSERT), Some(HOME), Some(PAGEUP), None, Some(UP)],
        &[Some(DELETE), Some(END), Some(PAGEDOWN), Some(LEFT), Some(DOWN), Some(RIGHT)]
      ]),
      {
        let mut rows = same_width(11, &[
          &[Some(NUMLOCK), Some(KPSLASH), Some(KPASTERISK), Some(KPMINUS)],
          &[Some(KP7), Some(KP8), Some(KP9), Some(KPPLUS)],
          &[Some(KP4), Some(KP5), Some(KP6)],
          &[Some(KP1), Some(KP2), Some(KP3), Some(KPENTER)]
        ]);
        rows.push(vec![(Some(KP0), 22), (Some(KPDOT), 11)]);
        rows
      },
      from_drawing(&ROWS[4 ..])
    ]
  };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Style {
  bold: bool,
  dim: bool,
  reverse: bool
}
const PLAIN: Style = Style { bold: false, dim: false, reverse: false };
const BOLD: Style = Style { bold: true, dim: false, reverse: false };
const DIM: Style = Style { bold: false, dim: true, reverse: false };

struct Screen {
  width: usize,
  height: usize,
  cells: Vec<(char, Style)>,
  cursor: Option<(usize, usize)>
}

impl Screen {
  fn new(width: usize, height: usize) -> Screen {
    Screen { width, height, cells: vec![(' ', PLAIN); width*height], cursor: None }
  }

  /// Cuts off what does not fit. Returns the column after the text.
  fn put(&mut self, x: usize, y: usize, text: &str, style: Style) -> usize {
    let mut x = x;
    for ch in text.chars() {
      if x < self.width && y < self.height {
        // A control character, such as in a file name, would break the screen
        self.cells[y*self.width + x] = (if ch.is_control() { '?' } else { ch }, style);
      }
      x += 1;
    }
    x
  }

  fn row(&self, y: usize) -> &[(char, Style)] {
    &self.cells[y*self.width .. (y + 1)*self.width]
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Focus {
  Modifiers,
  Views,
  Keys
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PromptKind {
  Code,
  Modifier,
  FindKey,
  SaveAs { then_quit: bool }
}

struct Prompt {
  kind: PromptKind,
  /// The keys of a code, with a `DIVIDER` between the steps of a sequence.
  /// Other prompts always have one part. An empty part is a place to add a key.
  parts: Vec<String>,
  /// The part being typed. Never a `DIVIDER`
  current: usize,
  /// The selected suggestion
  choice: usize,
  error: Option<String>
}

impl Prompt {
  fn text(&self) -> &str {
    &self.parts[self.current]
  }

  fn text_mut(&mut self) -> &mut String {
    self.error = None;
    self.choice = 0;
    &mut self.parts[self.current]
  }

  /// Without the empty part.
  fn keys(&self) -> Vec<String> {
    join_steps(split_steps(&self.parts))
  }

  /// The keys of the step being typed, without the empty part.
  fn step(&self) -> Vec<String> {
    let start = self.parts[.. self.current].iter().rposition(|p| p == DIVIDER).map_or(0, |i| i + 1);
    self.parts[start ..].iter().take_while(|p| *p != DIVIDER).filter(|p| !p.is_empty()).cloned().collect()
  }

  fn is_divider(&self, i: usize) -> bool {
    self.parts.get(i).map_or(false, |p| p == DIVIDER)
  }

  /// The divider next to the cursor. The cursor is after the current part.
  fn near_divider(&self) -> Option<usize> {
    let before = self.current.checked_sub(1).filter(|_| self.text().is_empty());
    before.into_iter().chain(Some(self.current + 1)).find(|i| self.is_divider(*i))
  }

  fn remove_divider(&mut self, i: usize) {
    self.parts.remove(i);
    if i < self.current {
      self.current -= 1;
    }
    self.error = None;
  }

  /// Moves to a new empty part before or after the current one. An empty part
  /// that is left behind disappears.
  fn go(&mut self, by: isize) {
    let position = if self.text().is_empty() {
      self.parts.remove(self.current);
      if self.current > 0 && self.is_divider(self.current - 1) && self.is_divider(self.current) {
        // The step disappears too
        self.parts.remove(self.current);
        if by < 0 { self.current - 1 } else { self.current }
      }
      else { (self.current as isize + by).max(0).min(self.parts.len() as isize) as usize }
    }
    else if by < 0 {
      self.current
    }
    else {
      self.current + 1
    };
    self.parts.insert(position, String::new());
    self.current = position;
    self.choice = 0;
    self.error = None;
  }
}

/// Leaves out empty parts, and steps without keys.
fn split_steps(parts: &[String]) -> Vec<Vec<String>> {
  parts.split(|p| p == DIVIDER)
    .map(|step| step.iter().filter(|p| !p.is_empty()).cloned().collect::<Vec<_>>())
    .filter(|step| !step.is_empty())
    .collect()
}

fn join_steps(steps: Vec<Vec<String>>) -> Vec<String> {
  steps.join(&DIVIDER.to_string())
}

struct Suggestion {
  text: String,
  is_new_alias: bool
}

struct Editor {
  /// For undo and redo
  history: Vec<EditableLayout>,
  position: usize,
  /// The text on the disk, or what a new layout starts with
  saved_text: String,
  path: Option<PathBuf>,
  /// Whether anything has been written, to `path`
  has_saved: bool,

  modifiers: Vec<Modifier>,
  /// Modifiers added to the list by name
  extra_modifiers: Vec<Modifier>,
  /// Keys added to the last view by name
  extra_keys: Vec<KeyCode>,

  focus: Focus,
  modifier_cursor: usize,
  view: usize,
  /// The selected key in each view
  selected: [KeyCode; 6],
  prompt: Option<Prompt>,
  is_quitting: bool,
  message: String,
  is_done: bool
}

impl Editor {
  fn new(layout: EditableLayout, path: Option<PathBuf>) -> Editor {
    Editor {
      saved_text: layout.text(),
      history: vec![layout],
      position: 0,
      path,
      has_saved: false,
      modifiers: vec![],
      extra_modifiers: vec![],
      extra_keys: vec![],
      focus: Focus::Keys,
      modifier_cursor: 0,
      view: 0,
      selected: [Q, F1, HOME, KP7, SPACE, K102ND],
      prompt: None,
      is_quitting: false,
      message: String::new(),
      is_done: false
    }
  }

  fn layout(&self) -> &EditableLayout {
    &self.history[self.position]
  }

  fn is_modified(&self) -> bool {
    self.layout().text() != self.saved_text
  }

  fn key(&self) -> KeyCode {
    self.selected[self.view]
  }

  fn rows(&self) -> Vec<Row> {
    if self.view != OTHER_VIEW {
      return VIEWS[self.view].clone();
    }
    self.other_keys().chunks(5).map(|keys| keys.iter().map(|k| (Some(*k), 15)).collect()).collect()
  }

  fn other_keys(&self) -> Vec<KeyCode> {
    let mut res = vec![K102ND];
    for key in self.layout().mapped_keys().into_iter().chain(self.extra_keys.iter().copied()) {
      if find_view(key) == OTHER_VIEW && !res.contains(&key) {
        res.push(key);
      }
    }
    res
  }

  fn modifier_items(&self) -> Vec<Modifier> {
    let aliases = self.layout().aliases();
    let mut res: Vec<Modifier> = aliases.iter().map(|(name, _)| Modifier::Alias(name.clone())).collect();
    for key in [LEFTSHIFT, RIGHTSHIFT, LEFTCTRL, RIGHTCTRL, LEFTALT, RIGHTALT, LEFTMETA, CAPSLOCK, TAB] {
      if !aliases.iter().any(|(_, keys)| keys.contains(&vec![key])) {
        res.push(Modifier::Key(key));
      }
    }
    for modifier in self.layout().layers().into_iter().flatten().chain(self.extra_modifiers.iter().cloned()) {
      if matches!(modifier, Modifier::Key(_)) && !res.contains(&modifier) {
        res.push(modifier);
      }
    }
    res
  }

  fn toggle_modifier(&mut self, modifier: &Modifier) {
    if self.modifiers.contains(modifier) {
      self.modifiers.retain(|m| m != modifier);
      return;
    }
    // The same key can't be held twice, e.g. for @shift and for LEFTSHIFT
    let keys = self.layout().modifier_keys(modifier).concat();
    let mut modifiers = self.modifiers.clone();
    modifiers.retain(|m| !self.layout().modifier_keys(m).concat().iter().any(|k| keys.contains(k)));
    modifiers.push(modifier.clone());
    self.set_modifiers(modifiers);
  }

  /// Puts them in the order of the list. Leaves out those that don't exist.
  fn set_modifiers(&mut self, modifiers: Vec<Modifier>) {
    self.modifiers = self.modifier_items().into_iter().filter(|m| modifiers.contains(m)).collect();
  }

  fn change(&mut self, layout: EditableLayout) {
    if layout.text() != self.layout().text() {
      self.history.truncate(self.position + 1);
      self.history.push(layout);
      self.position += 1;
    }
    self.after_change();
  }

  /// Some modifiers and keys are only there because of the mappings.
  fn after_change(&mut self) {
    self.set_modifiers(self.modifiers.clone());
    self.modifier_cursor = self.modifier_cursor.min(self.modifier_items().len());
    if !self.other_keys().contains(&self.selected[OTHER_VIEW]) {
      self.selected[OTHER_VIEW] = K102ND;
    }
  }

  fn combination_name(&self) -> String {
    let mut names: Vec<String> = self.modifiers.iter().map(modifier_name).collect();
    names.push(key_name(&self.key()));
    names.join(" ")
  }

  // Input

  fn handle_key(&mut self, key: KeyEvent) {
    self.message.clear();
    if self.is_quitting {
      self.is_quitting = false;
      match key.code {
        Key::Char('y') | Key::Char('Y') if self.is_modified() => self.save(true),
        Key::Char('n') | Key::Char('N') if self.is_modified() => self.is_done = true,
        Key::Char('y') | Key::Char('Y') => self.is_done = true,
        _ => ()
      }
    }
    else if self.prompt.is_some() {
      self.handle_prompt_key(key);
    }
    else if key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) {
      match key.code {
        Key::Char(ch) if key.modifiers.contains(KeyModifiers::CONTROL) => self.handle_command(ch.to_ascii_lowercase()),
        _ => ()
      }
    }
    else {
      match key.code {
        Key::Esc => self.is_quitting = true,
        _ => match self.focus {
          Focus::Modifiers => self.handle_modifiers_key(key.code),
          Focus::Views => self.handle_views_key(key.code),
          Focus::Keys => self.handle_grid_key(key.code)
        }
      }
    }
  }

  fn handle_command(&mut self, ch: char) {
    match ch {
      's' => self.save(false),
      'q' | 'c' => {
        if self.is_modified() {
          self.is_quitting = true;
        } else {
          self.is_done = true;
        }
      },
      'z' if self.position > 0 => {
        self.position -= 1;
        self.after_change();
      },
      'z' => self.message = "Nothing to undo.".to_string(),
      'y' if self.position + 1 < self.history.len() => {
        self.position += 1;
        self.after_change();
      },
      'y' => self.message = "Nothing to redo.".to_string(),
      'f' => self.open_prompt(PromptKind::FindKey, String::new()),
      _ => ()
    }
  }

  fn handle_modifiers_key(&mut self, key: Key) {
    let items = self.modifier_items();
    match key {
      Key::Left => self.modifier_cursor = self.modifier_cursor.saturating_sub(1),
      Key::Right => self.modifier_cursor = (self.modifier_cursor + 1).min(items.len()),
      Key::Home => self.modifier_cursor = 0,
      Key::End => self.modifier_cursor = items.len(),
      Key::Down => self.focus = Focus::Views,
      Key::Char(' ') | Key::Enter => match items.get(self.modifier_cursor) {
        Some(modifier) => self.toggle_modifier(modifier),
        None => self.open_prompt(PromptKind::Modifier, String::new())
      },
      _ => ()
    }
  }

  fn handle_views_key(&mut self, key: Key) {
    match key {
      Key::Left => self.switch_view(VIEW_NAMES.len() - 1),
      Key::Right => self.switch_view(1),
      Key::Up => self.focus = Focus::Modifiers,
      Key::Down | Key::Enter => self.focus = Focus::Keys,
      _ => ()
    }
  }

  fn switch_view(&mut self, by: usize) {
    self.view = (self.view + by) % VIEW_NAMES.len();
  }

  fn handle_grid_key(&mut self, key: Key) {
    match key {
      Key::Left => self.move_sideways(-1),
      Key::Right => self.move_sideways(1),
      Key::Up => self.move_vertically(-1),
      Key::Down => self.move_vertically(1),
      Key::Enter => {
        let text = self.layout().code_text(&self.modifiers, self.key());
        self.edit_code(text);
      },
      Key::Char(ch) => self.edit_code(ch.to_string()),
      Key::Delete | Key::Backspace => self.clear_key(),
      _ => ()
    }
  }

  fn move_sideways(&mut self, by: isize) {
    let rows = self.rows();
    let row = rows.iter().map(|row| row.iter().filter_map(|(k, _)| *k).collect::<Vec<_>>())
      .find(|keys| keys.contains(&self.key())).unwrap_or_default();
    let i = row.iter().position(|k| *k == self.key()).unwrap_or(0) as isize + by;
    if i >= 0 && (i as usize) < row.len() {
      self.selected[self.view] = row[i as usize];
    }
  }

  fn move_vertically(&mut self, by: isize) {
    // Twice the centers, to avoid fractions
    let centers: Vec<Vec<(KeyCode, isize)>> = self.rows().iter().map(|row| {
      let mut x = 0;
      row.iter().filter_map(|(key, width)| {
        let center = (2*x + width) as isize;
        x += width;
        key.map(|k| (k, center))
      }).collect()
    }).collect();
    let selected = centers.iter().enumerate()
      .find_map(|(y, row)| row.iter().find(|(k, _)| *k == self.key()).map(|(_, x)| (*x, y as isize)));
    if let Some((x, y)) = selected {
      if y + by < 0 {
        self.focus = Focus::Views;
      }
      else if let Some(row) = centers.get((y + by) as usize) {
        if let Some((key, _)) = row.iter().min_by_key(|(_, center)| (center - x).abs()) {
          self.selected[self.view] = *key;
        }
      }
    }
  }

  fn edit_code(&mut self, text: String) {
    if self.layout().cell(&self.modifiers, self.key()) == Cell::Held {
      self.message = format!("{} is one of the modifiers above, so it can't be mapped here.", key_name(&self.key()));
    }
    else {
      self.open_prompt(PromptKind::Code, text);
    }
  }

  fn clear_key(&mut self) {
    match self.layout().clear(&self.modifiers, self.key()) {
      Ok(Some(layout)) => {
        self.change(layout);
        if self.layout().cell(&self.modifiers, self.key()) != Cell::Empty {
          self.message = "Cleared, but a mapping written for other modifiers still applies.".to_string();
        }
      },
      Ok(None) => if let Cell::Mapped { .. } = self.layout().cell(&self.modifiers, self.key()) {
        self.message = "This mapping is written for other modifiers. Select those to clear it.".to_string();
      },
      Err(error) => self.message = error
    }
  }

  fn open_prompt(&mut self, kind: PromptKind, text: String) {
    let parts = if kind == PromptKind::Code { split_code(&text) } else { vec![text] };
    self.prompt = Some(Prompt { kind, current: parts.len() - 1, parts, choice: 0, error: None });
  }

  fn handle_prompt_key(&mut self, key: KeyEvent) {
    let suggestions = self.suggestions();
    let prompt = match &mut self.prompt {
      Some(prompt) => prompt,
      None => return
    };
    let is_code = prompt.kind == PromptKind::Code;
    let is_control = key.modifiers.contains(KeyModifiers::CONTROL);

    match key.code {
      Key::Esc => self.prompt = None,
      Key::Char('c') if is_control => self.prompt = None,
      Key::Char('u') if is_control => prompt.text_mut().clear(),
      Key::Char(' ') if is_code && !prompt.text().is_empty() => self.add_key(),
      Key::Char(ch) if is_code && ch.to_string() == DIVIDER => (),
      Key::Char(ch) if !key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) => {
        prompt.text_mut().push(ch);
      },
      Key::Backspace if prompt.text().is_empty() && prompt.current > 0 && prompt.is_divider(prompt.current - 1) => {
        prompt.remove_divider(prompt.current - 1);
      },
      Key::Backspace if prompt.text().is_empty() && prompt.current > 0 => {
        // Continue with the key before
        prompt.parts.remove(prompt.current);
        prompt.current -= 1;
        prompt.text_mut();
      },
      Key::Backspace => {
        prompt.text_mut().pop();
      },
      Key::Down | Key::Right if !suggestions.is_empty() => prompt.choice = (prompt.choice + 1) % suggestions.len(),
      Key::Up | Key::Left if !suggestions.is_empty() => prompt.choice = (prompt.choice + suggestions.len() - 1) % suggestions.len(),
      Key::Left | Key::Right if is_code => {
        let by = if key.code == Key::Left { -1 } else { 1 };
        if self.take_suggestion() {
          if let Some(prompt) = &mut self.prompt {
            prompt.go(by);
          }
        }
      },
      Key::Tab if is_code => if !prompt.text().is_empty() {
        self.add_key();
      },
      Key::Tab => {
        self.take_suggestion();
      },
      Key::F(3) => if let Some((_, keys)) = self.swapped_keys() {
        if let Some(prompt) = &mut self.prompt {
          prompt.current = keys.len() - 1;
          prompt.parts = keys;
          prompt.text_mut();
        }
      },
      Key::F(4) if is_code => self.toggle_divider(),
      Key::Enter => {
        if self.take_suggestion() {
          self.accept_prompt();
        }
      },
      _ => ()
    }
  }

  /// Replaces what is typed by the selected suggestion. If there is none, shows
  /// an error and returns false.
  fn take_suggestion(&mut self) -> bool {
    let suggestions = self.suggestions();
    let aliases = self.layout().aliases();
    let prompt = match &mut self.prompt {
      Some(prompt) => prompt,
      None => return false
    };
    if prompt.text().is_empty() || matches!(prompt.kind, PromptKind::SaveAs { .. }) {
      return true;
    }
    match suggestions.into_iter().nth(prompt.choice) {
      Some(suggestion) => {
        *prompt.text_mut() = suggestion.text;
        true
      },
      None => {
        // An alias that exists is only left out if it can't be used here
        let is_alias = aliases.iter().any(|(name, _)| name == prompt.text());
        prompt.error = match parse_code_keys(&prompt.keys(), &self.modifiers) {
          Err(error) if is_alias => Some(error),
          _ if prompt.text().contains('+') => {
            Some(format!("Nothing is named {}. Put a space between keys, not a +.", prompt.text()))
          },
          _ => Some(format!("Nothing is named {}", prompt.text()))
        };
        false
      }
    }
  }

  /// Starts another step of a sequence at the cursor, or if there is a divider
  /// already, joins the two steps.
  fn toggle_divider(&mut self) {
    if !self.take_suggestion() {
      return;
    }
    if let Some(prompt) = &mut self.prompt {
      if let Some(i) = prompt.near_divider() {
        prompt.remove_divider(i);
        return;
      }
      // The keys before the cursor become a step of their own
      let end = if prompt.text().is_empty() { prompt.current } else { prompt.current + 1 };
      let start = prompt.parts[.. end].iter().rposition(|p| p == DIVIDER).map_or(0, |i| i + 1);
      if start == end {
        prompt.error = Some("First type the key that comes before".to_string());
        return;
      }
      match parse_step(&prompt.parts[start .. end], &self.modifiers) {
        Ok(_) => {
          if !prompt.text().is_empty() {
            prompt.go(1);
          }
          prompt.parts.insert(prompt.current, DIVIDER.to_string());
          prompt.current += 1;
          prompt.error = None;
        },
        Err(error) => prompt.error = Some(error)
      }
    }
  }

  /// Takes the suggestion and makes a place for another key after it.
  fn add_key(&mut self) {
    if !self.take_suggestion() {
      return;
    }
    if let Some(prompt) = &mut self.prompt {
      let mut keys = prompt.step();
      if prompt.current + 1 == prompt.parts.len() || prompt.is_divider(prompt.current + 1) {
        // Is it possible to add anything at all?
        let other = ["F23", "F24"].iter().find(|k| !keys.iter().any(|k2| k2 == *k));
        keys.extend(other.map(|k| k.to_string()));
      }
      match parse_code_keys(&keys, &self.modifiers) {
        Ok(_) => prompt.go(1),
        Err(error) => prompt.error = Some(error)
      }
    }
  }

  /// The keys of the code, with the selected suggestion instead of what is
  /// typed.
  fn chosen_keys(&self) -> Vec<String> {
    match &self.prompt {
      None => vec![],
      Some(prompt) => {
        let mut parts = prompt.parts.clone();
        if let Some(suggestion) = self.suggestions().into_iter().nth(prompt.choice) {
          parts[prompt.current] = suggestion.text;
        }
        join_steps(split_steps(&parts))
      }
    }
  }

  /// If there are modifiers after another key, the first of those, and the keys
  /// in the usual order.
  fn swapped_keys(&self) -> Option<(String, Vec<String>)> {
    if self.prompt.as_ref().map(|p| p.kind) != Some(PromptKind::Code) {
      return None;
    }
    let is_modifier = |name: &String| match parse_modifier_name(name) {
      Ok(Modifier::Key(key)) => is_modifier(&key),
      Ok(Modifier::Alias(_)) => true,
      Err(_) => false
    };
    let mut steps = split_steps(&self.chosen_keys());
    let first = steps.iter()
      .find_map(|step| step.iter().skip_while(|k| is_modifier(k)).find(|k| is_modifier(k)))?.clone();
    for step in &mut steps {
      // Keeps the order otherwise
      step.sort_by_key(|k| !is_modifier(k));
    }
    Some((first, join_steps(steps)))
  }

  fn accept_prompt(&mut self) {
    if let Some(prompt) = self.prompt.take() {
      let result = match prompt.kind {
        PromptKind::Code => self.accept_code(&prompt.keys()),
        PromptKind::Modifier => self.accept_modifier(prompt.text()),
        PromptKind::FindKey => self.accept_key(prompt.text()),
        PromptKind::SaveAs { then_quit } => self.accept_path(prompt.text(), then_quit)
      };
      if let Err(error) = result {
        self.prompt = Some(Prompt { error: Some(error), ..prompt });
      }
    }
  }

  fn accept_code(&mut self, keys: &[String]) -> Result<(), String> {
    if keys.is_empty() {
      self.clear_key();
      return Ok(());
    }
    let code = parse_code_keys(keys, &self.modifiers)?;
    // Leaving a mapping as it is should not copy it to other modifiers
    if parse_code(&self.layout().code_text(&self.modifiers, self.key()), &self.modifiers).as_ref() == Ok(&code) {
      return Ok(());
    }
    let (layout, notes) = self.layout().set(&self.modifiers, self.key(), &code)?;
    self.change(layout);
    self.message = notes.join(" ");
    if let (Code::Alias(name), true) = (&code, self.message.is_empty()) {
      self.message = format!("{} is now one of the modifiers above.", name);
    }
    if has_misleading_menu_key(keys) && self.message.is_empty() {
      self.message = format!("{}, if that is the one you want.", MENU_NOTE);
    }
    Ok(())
  }

  fn accept_modifier(&mut self, text: &str) -> Result<(), String> {
    let modifier = parse_modifier_name(text)?;
    if self.layout().modifier_keys(&modifier).is_empty() {
      return Err(format!("There is no {0} yet. To add it, select no modifiers and give a key the code {0}", modifier_name(&modifier)));
    }
    if !self.modifier_items().contains(&modifier) {
      self.extra_modifiers.push(modifier.clone());
    }
    if !self.modifiers.contains(&modifier) {
      self.toggle_modifier(&modifier);
    }
    self.modifier_cursor = self.modifier_items().iter().position(|m| *m == modifier).unwrap_or(0);
    Ok(())
  }

  fn accept_key(&mut self, text: &str) -> Result<(), String> {
    match parse_modifier_name(text)? {
      Modifier::Alias(name) => Err(format!("{} is not the name of a key", name)),
      Modifier::Key(key) => {
        self.view = find_view(key);
        if self.view == OTHER_VIEW {
          self.extra_keys.push(key);
        }
        self.selected[self.view] = key;
        self.focus = Focus::Keys;
        Ok(())
      }
    }
  }

  fn accept_path(&mut self, text: &str, then_quit: bool) -> Result<(), String> {
    let text = text.trim();
    if text.is_empty() {
      return Err("Enter the name of a file".to_string());
    }
    let path = match (text.strip_prefix("~/"), std::env::var_os("HOME")) {
      (Some(rest), Some(home)) => PathBuf::from(home).join(rest),
      _ => PathBuf::from(text)
    };
    if path.exists() {
      return Err(format!("{} already exists. Choose another name", text));
    }
    self.write(&path)?;
    self.path = Some(path);
    self.is_done = then_quit;
    Ok(())
  }

  fn save(&mut self, then_quit: bool) {
    match self.path.clone() {
      None => self.open_prompt(PromptKind::SaveAs { then_quit }, String::new()),
      Some(path) => match self.write(&path) {
        Ok(()) => self.is_done = then_quit,
        Err(error) => self.message = error
      }
    }
  }

  fn write(&mut self, path: &Path) -> Result<(), String> {
    let text = self.layout().text();
    std::fs::write(path, &text).map_err(|e| format!("Error writing {}: {}", path.display(), e))?;
    self.saved_text = text;
    self.has_saved = true;
    self.message = format!("Saved {}.", path.display());
    Ok(())
  }

  /// What the part being typed can stand for, with the most likely first.
  fn suggestions(&self) -> Vec<Suggestion> {
    let prompt = match &self.prompt {
      Some(prompt) if !matches!(prompt.kind, PromptKind::SaveAs { .. }) => prompt,
      _ => return vec![]
    };
    let typed = if prompt.text() == " " { "space" } else { prompt.text().trim() };
    if typed.is_empty() {
      return vec![];
    }
    let part = typed.to_uppercase();
    let is_char = typed.chars().count() == 1;
    let is_whole_code = prompt.kind == PromptKind::Code && prompt.parts.iter().filter(|p| !p.is_empty()).count() == 1;

    // Lower ranks come first
    let mut names: Vec<(usize, String)> = vec![];
    if is_char && typed.chars().all(|ch| CHAR_ACCESS_MAP.contains_key(&ch)) {
      names.push((0, typed.to_string()));
    }
    if is_whole_code && "NONE".starts_with(&part) {
      names.push((if part == "NONE" { 0 } else { 5 }, "none".to_string()));
    }

    let can_make_alias = is_whole_code && self.modifiers.iter().all(|m| matches!(m, Modifier::Key(_)));
    let aliases = self.layout().aliases();
    for (name, _) in &aliases {
      let is_held = prompt.kind == PromptKind::Code && self.modifiers.contains(&Modifier::Alias(name.clone()));
      if is_held || can_make_alias || prompt.kind == PromptKind::Modifier {
        let upper = name.to_uppercase();
        if upper == part {
          names.push((0, name.clone()));
        }
        else if upper.starts_with(&part) || upper[1 ..].starts_with(&part) {
          // With @shift held, typing another shift would only release it
          names.push((if is_held { 1 } else { 4 }, name.clone()));
        }
      }
    }

    for key in crate::key_codes::get_all_keyboard_key_codes() {
      let name = key_name(&key);
      let is_common = find_view(key) != OTHER_VIEW;
      // Not one of the other names, because MENU is a different key
      let is_menu = key == COMPOSE && "MENU".starts_with(&part);
      let has_other_name = is_menu || OTHER_NAMES.iter().any(|(other, k)| *k == key && other.to_uppercase().starts_with(&part));
      let rank = if name == part {
        // The character is already there
        if is_char { continue; }
        0
      }
      else if has_other_name && !is_char { 2 }
      else if is_common && name.starts_with(&part) { 3 }
      else if is_common && name.contains(&part) && !is_char { 5 }
      else if name.starts_with(&part) { 6 }
      else if name.contains(&part) && !is_char { 7 }
      else { continue };
      names.push((rank, name));
    }
    names.sort_by_key(|(rank, name)| (*rank, name.len()));

    let is_new_alias = can_make_alias && check_alias_name(typed).is_ok() && typed.starts_with('@')
      && !aliases.iter().any(|(name, _)| name == typed);
    names.into_iter().map(|(_, text)| Suggestion { text, is_new_alias: false })
      .chain(if is_new_alias { Some(Suggestion { text: typed.to_string(), is_new_alias }) } else { None })
      .collect()
  }

  // Output

  fn draw(&self, width: usize, height: usize) -> Screen {
    let mut screen = Screen::new(width, height);
    if width < MIN_WIDTH || height < MIN_HEIGHT {
      screen.put(0, 0, &format!("Please enlarge the terminal to {}x{}.", MIN_WIDTH, MIN_HEIGHT), PLAIN);
      return screen;
    }

    let name = self.path.as_ref().map_or("new layout".to_string(), |p| p.display().to_string());
    let state = if self.is_modified() { " (not saved)" } else { "" };
    let reverse = Style { reverse: true, ..PLAIN };
    screen.put(0, 0, &format!("{:<1$}", format!(" {}{}", name, state), width), reverse);

    let mut y = 1;
    let layer = if self.modifiers.is_empty() {
      "no modifiers".to_string()
    } else {
      format!("the following modifiers: {}", self.modifiers.iter().map(modifier_name).collect::<Vec<_>>().join(" "))
    };
    screen.put(0, y, &format!("You are viewing the layer with {}", layer), BOLD);
    // Besides the list, the grid and the details, 6 lines are always there
    let max_height = height - MIN_GRID_HEIGHT - DETAILS_HEIGHT - 6;
    let modifiers_height = self.modifiers_height(width).min(max_height);
    // Blank lines between the sections, as far as there is room
    let num_blank = (max_height - modifiers_height).min(3);
    let blank = |when: usize| if num_blank >= when { 1 } else { 0 };
    let (blank_1, blank_2, blank_3) = (blank(2), blank(1), blank(3));
    y += 1 + blank_1;
    self.draw_modifiers(&mut screen, y, modifiers_height);
    y += modifiers_height;
    screen.put(0, y, "Select and deselect modifiers above to view a different layer (arrows, Space)", PLAIN);
    y += 1 + blank_2;
    screen.put(0, y, "Select region of keyboard to edit (arrows):", BOLD);
    self.draw_views(&mut screen, y + 1);
    y += 2 + blank_3;
    let details = height - 1 - DETAILS_HEIGHT;
    self.draw_keys(&mut screen, y, details - y);
    match &self.prompt {
      Some(prompt) => self.draw_prompt(&mut screen, prompt, details),
      None => self.draw_details(&mut screen, details)
    }
    self.draw_help(&mut screen, height - 1);
    screen
  }

  /// The list of modifiers, and the place of each one.
  fn place_modifiers(&self, width: usize) -> Vec<(String, usize, usize)> {
    const INDENT: usize = 2;
    let texts = self.modifier_items().into_iter().map(|m| {
      format!("[{}] {}", if self.modifiers.contains(&m) { "x" } else { " " }, modifier_name(&m))
    }).chain(Some("other...".to_string()));

    let (mut x, mut y) = (INDENT, 0);
    texts.map(|text| {
      let len = text.chars().count();
      if x > INDENT && x + len > width {
        x = INDENT;
        y += 1;
      }
      let place = (text, x, y);
      x += len + 2;
      place
    }).collect()
  }

  fn modifiers_height(&self, width: usize) -> usize {
    self.place_modifiers(width).last().map_or(0, |(_, _, y)| y + 1)
  }

  fn draw_modifiers(&self, screen: &mut Screen, top: usize, height: usize) {
    let places = self.place_modifiers(screen.width);
    let scroll = (places[self.modifier_cursor].2 + 1).saturating_sub(height);
    for (i, (text, x, y)) in places.into_iter().enumerate() {
      if y >= scroll && y < scroll + height {
        let is_on = text.starts_with("[x]");
        let is_selected = self.focus == Focus::Modifiers && i == self.modifier_cursor;
        screen.put(x, top + y - scroll, &text, Style { bold: is_on, dim: false, reverse: is_selected });
      }
    }
  }

  fn draw_views(&self, screen: &mut Screen, y: usize) {
    let mut x = 1;
    for (i, name) in VIEW_NAMES.iter().enumerate() {
      let is_current = i == self.view;
      let text = if is_current { format!("[{}]", name) } else { format!(" {} ", name) };
      let style = Style { bold: is_current, dim: false, reverse: is_current && self.focus == Focus::Views };
      x = screen.put(x, y, &text, style) + 1;
    }
  }

  fn draw_keys(&self, screen: &mut Screen, top: usize, max_height: usize) {
    let rows = self.rows();
    let selected_row = rows.iter().position(|row| row.iter().any(|(k, _)| *k == Some(self.key()))).unwrap_or(0);
    // A border and two lines of text, or one line if there is no room for two
    let key_height = if rows.len()*3 + 1 <= max_height { 3 } else { 2 };
    let max_rows = (max_height - 1)/key_height;
    let scroll = (selected_row + 1).saturating_sub(max_rows);

    // Which of the four directions the lines at each point go to
    const UP: u8 = 1;
    const DOWN: u8 = 2;
    const LEFT: u8 = 4;
    const RIGHT: u8 = 8;
    let mut lines: BTreeMap<(usize, usize), u8> = BTreeMap::new();
    let mut add = |x: usize, y: usize, directions: u8| *lines.entry((x, y)).or_insert(0) |= directions;

    let mut keys = vec![];
    for (i, row) in rows.iter().skip(scroll).take(max_rows).enumerate() {
      let y = top + i*key_height;
      let mut x = 0;
      for (key, width) in row {
        if let Some(key) = key {
          keys.push((*key, x, y, *width));
          let (right, bottom) = (x + width, y + key_height);
          for (y, vertical) in [(y, DOWN), (bottom, UP)] {
            add(x, y, vertical | RIGHT);
            add(right, y, vertical | LEFT);
            for x in x + 1 .. right {
              add(x, y, LEFT | RIGHT);
            }
          }
          for y in y + 1 .. bottom {
            add(x, y, UP | DOWN);
            add(right, y, UP | DOWN);
          }
        }
        x += width;
      }
    }
    for ((x, y), directions) in lines {
      const VERTICAL: u8 = UP | DOWN;
      const HORIZONTAL: u8 = LEFT | RIGHT;
      let ch = match (directions & VERTICAL, directions & HORIZONTAL) {
        (VERTICAL, 0) => "│",
        (0, HORIZONTAL) => "─",
        (DOWN, RIGHT) => "┌",
        (DOWN, LEFT) => "┐",
        (UP, RIGHT) => "└",
        (UP, LEFT) => "┘",
        (VERTICAL, RIGHT) => "├",
        (VERTICAL, LEFT) => "┤",
        (DOWN, _) => "┬",
        (UP, _) => "┴",
        _ => "┼"
      };
      screen.put(x, y, ch, DIM);
    }

    for (key, x, y, width) in keys {
      let inner = width - 1;
      let is_selected = key == self.key();
      let reverse = is_selected && self.focus == Focus::Keys;
      let label: String = physical_label(key, inner).chars().take(inner).collect();
      screen.put(x + 1, y, &label, Style { reverse, bold: is_selected, dim: false });

      let (upper, lower, style) = match self.layout().cell(&self.modifiers, key) {
        Cell::Held => (String::new(), "#".repeat(inner), DIM),
        Cell::Empty => (String::new(), String::new(), PLAIN),
        Cell::Mapped { action, is_inherited, .. } => {
          let label = label_action(&action, inner, " ");
          (label.modifiers, label.text, if is_inherited { DIM } else { BOLD })
        }
      };
      let style = Style { reverse, ..style };
      if key_height == 3 {
        screen.put(x + 1, y + 1, &format!("{:^1$}", upper, inner), style);
        screen.put(x + 1, y + 2, &format!("{:^1$}", lower, inner), style);
      }
      else {
        let text = if upper.is_empty() { lower } else { format!("{} {}", upper, lower) };
        let text: String = text.chars().take(inner).collect();
        screen.put(x + 1, y + 1, &format!("{:^1$}", text, inner), style);
      }
    }
  }

  fn draw_details(&self, screen: &mut Screen, y: usize) {
    let name = self.combination_name();
    let (text, entry) = match self.layout().cell(&self.modifiers, self.key()) {
      Cell::Held => (format!("Current mapping: none, because {} is one of the modifiers above", key_name(&self.key())), None),
      Cell::Empty => (format!("Current mapping: none for {}", name), None),
      Cell::Mapped { action, to, is_inherited, exceptions, entry } => {
        let mut text = format!("Current mapping: pressing {} ", name);
        match &action {
          Action::Alias(alias) => text.push_str(&format!("turns on the modifier @{}", alias)),
          Action::Keys { .. } if to.is_empty() => text.push_str("does nothing"),
          Action::Keys { .. } | Action::Sequence(_) => {
            let description = to.iter().map(|step| step.iter().map(key_name).collect::<Vec<_>>().join(" "))
              .collect::<Vec<_>>().join(", then ");
            text.push_str(&format!("types {}", description));
            let code = self.layout().code_text(&self.modifiers, self.key());
            if code.chars().count() == 1 && code.to_uppercase() != description {
              text.push_str(&format!(" ({} in US keyboard layout)", code));
            }
          }
        }
        if is_inherited {
          text.push_str(", because of a mapping for other modifiers");
        }
        else if !exceptions.is_empty() {
          let names: Vec<String> = exceptions.iter()
            .map(|c| c.iter().map(key_name).collect::<Vec<_>>().join(" ")).collect();
          text.push_str(&format!(", but not with {}", names.join(" or ")));
        }
        (text, Some(entry))
      }
    };

    let text_lines = wrap(&text, screen.width);
    let text_height = text_lines.len().min(DETAILS_HEIGHT - 1);
    for (i, line) in text_lines.iter().take(text_height).enumerate() {
      screen.put(0, y + i, line, PLAIN);
    }
    if let Some(entry) = entry {
      let room = DETAILS_HEIGHT - text_height;
      let json: Vec<char> = self.layout().entry_text(entry).chars().collect();
      for (i, line) in json.chunks(screen.width - 2).take(room).enumerate() {
        screen.put(2, y + text_height + i, &line.iter().collect::<String>(), DIM);
      }
      if json.len() > room*(screen.width - 2) {
        screen.put(screen.width - 3, y + DETAILS_HEIGHT - 1, "...", DIM);
      }
    }
  }

  fn draw_prompt(&self, screen: &mut Screen, prompt: &Prompt, y: usize) {
    let label = match prompt.kind {
      PromptKind::Code => format!("{}: ", self.combination_name()),
      PromptKind::Modifier => "Key to use as a modifier: ".to_string(),
      PromptKind::FindKey => "Go to key: ".to_string(),
      PromptKind::SaveAs { .. } => "Save as: ".to_string()
    };
    let x = screen.put(0, y, &label, BOLD);
    // The cursor comes after the part being typed. If there is nothing yet, a
    // line shows where the key will go.
    let mut before: String = prompt.parts[.. prompt.current].iter().map(|p| format!("{} ", p)).collect();
    before.push_str(prompt.text());
    let mut after = if prompt.text().is_empty() && prompt.parts.len() > 1 { "____".to_string() } else { String::new() };
    after.extend(prompt.parts[prompt.current + 1 ..].iter().map(|p| format!(" {}", p)));
    // Show the end of a long text
    let room = screen.width.saturating_sub(x + 1);
    let skip = before.chars().count().saturating_sub(room);
    let x = screen.put(x, y, &before.chars().skip(skip).collect::<String>(), PLAIN);
    screen.put(x, y, &after, PLAIN);
    screen.cursor = Some((x.min(screen.width - 1), y));

    let keys = self.chosen_keys();
    let hint = match (&prompt.error, prompt.kind) {
      (Some(error), _) => error.clone(),
      (None, PromptKind::SaveAs { .. }) => String::new(),
      (None, PromptKind::Code) if keys.is_empty() => {
        "e.g.  a  A  <  left  ctrl left  none (does nothing).  Empty: no mapping".to_string()
      },
      (None, PromptKind::Code) => match parse_code_keys(&keys, &self.modifiers) {
        Ok(Code::Alias(name)) => format!("= turns on the modifier {}", name),
        Ok(code) => format!("= {}", describe_code(&code)),
        Err(error) => error
      },
      (None, _) => "e.g.  capslock  f13  mute  space".to_string()
    };
    let hint_lines = wrap(&hint, screen.width - 2);
    let mut x = 2;
    for (i, line) in hint_lines.iter().take(2).enumerate() {
      x = screen.put(2, y + 1 + i, line, if prompt.error.is_some() { BOLD } else { PLAIN });
    }
    if prompt.error.is_none() {
      if let Some((modifier, _)) = self.swapped_keys() {
        screen.put(x + 3, y + 1, &format!("Swap to put {} first: F3", modifier), BOLD);
      }
      else if has_misleading_menu_key(&keys) {
        screen.put(x + 3, y + 1, MENU_NOTE, BOLD);
      }
    }

    if hint_lines.len() > 1 {
      // There is no room for the suggestions
      return;
    }

    let suggestions: Vec<String> = self.suggestions().into_iter()
      .map(|s| if s.is_new_alias { format!("{} (new modifier)", s.text) } else { s.text }).collect();
    if prompt.text().is_empty() && prompt.kind == PromptKind::Code && !keys.is_empty() {
      let text = if prompt.near_divider().is_some() {
        "Type a key. The keys on each side of → are typed one after another."
      } else {
        "Type another key. All the keys are pressed together. To type it after them: F4"
      };
      screen.put(2, y + 2, text, PLAIN);
    }
    // Leave out the first ones if the selected one would not fit otherwise
    let room = screen.width - 2;
    let width = |names: &[String]| names.iter().map(|n| n.chars().count() + 2).sum::<usize>();
    let mut first = 0;
    while first < prompt.choice && width(&suggestions[first ..= prompt.choice]) > room {
      first += 1;
    }
    let mut x = 1;
    for (i, name) in suggestions.iter().enumerate().skip(first) {
      if x + name.chars().count() + 2 > screen.width {
        break;
      }
      let style = Style { reverse: i == prompt.choice, ..PLAIN };
      x = screen.put(x, y + 2, &format!(" {} ", name), style);
    }
  }

  fn draw_help(&self, screen: &mut Screen, y: usize) {
    let bar = if self.is_quitting && self.is_modified() {
      "Save before quitting?  y Save | n Discard changes | Esc Keep editing"
    }
    else if self.is_quitting {
      "Quit?  y Quit | Esc Keep editing"
    }
    else if !self.message.is_empty() {
      &self.message
    }
    else if let Some(prompt) = &self.prompt {
      match prompt.kind {
        PromptKind::Code if prompt.text().is_empty() && prompt.parts.len() > 1 => {
          if prompt.near_divider().is_some() {
            "Enter OK | ←→ Add before or after | F4 Remove the → | Esc Cancel"
          } else {
            "Enter OK | ←→ Add before or after | F4 Then type | Backspace Back | Esc Cancel"
          }
        },
        PromptKind::Code => "Enter OK | Space Press another key too | F4 Then type | ←→ Choose | Esc Cancel",
        PromptKind::SaveAs { .. } => "Enter Save | Esc Cancel",
        _ => "Enter OK | ←→ Choose | Esc Cancel"
      }
    }
    else {
      match self.focus {
        Focus::Keys if self.view == OTHER_VIEW => "Type to edit | Del Clear | Ctrl+F Add a key here | Ctrl+S Save | Esc Quit",
        Focus::Keys => "Type to edit | Del Clear | Ctrl+Z Undo | Ctrl+S Save | Ctrl+Q Quit",
        Focus::Modifiers => "←→ Move | Space Select or deselect | ↓ Back to the keys | Esc Quit",
        Focus::Views => "←→ Select region | ↑ Modifiers | ↓ Back to the keys | Esc Quit"
      }
    };
    let style = if self.is_quitting || !self.message.is_empty() { BOLD } else { DIM };
    screen.put(0, y, bar, style);
  }
}

fn has_misleading_menu_key(keys: &[String]) -> bool {
  MISLEADING_MENU_KEYS.iter().any(|menu| keys.contains(&key_name(menu)))
}

fn wrap(text: &str, width: usize) -> Vec<String> {
  let mut res = vec![String::new()];
  for word in text.split(' ') {
    let line = res.last_mut().unwrap();
    if line.is_empty() {
      line.push_str(word);
    }
    else if line.chars().count() + 1 + word.chars().count() <= width {
      line.push(' ');
      line.push_str(word);
    }
    else {
      res.push(word.to_string());
    }
  }
  res
}

/// What is printed on the key.
fn physical_label(key: KeyCode, width: usize) -> String {
  match key {
    KPSLASH => "/".to_string(),
    KPASTERISK => "*".to_string(),
    KPMINUS => "-".to_string(),
    KPPLUS => "+".to_string(),
    KPDOT => ".".to_string(),
    KPENTER => "Enter".to_string(),
    KP0 | KP1 | KP2 | KP3 | KP4 | KP5 | KP6 | KP7 | KP8 | KP9 => key_name(&key)[2 ..].to_string(),
    _ => match KEY_CHARS.get(&(false, key)) {
      Some(ch) => ch.to_uppercase().to_string(),
      None => short_name(&key, width)
    }
  }
}

fn find_view(key: KeyCode) -> usize {
  VIEWS.iter().position(|rows| rows.iter().flatten().any(|(k, _)| *k == Some(key))).unwrap_or(OTHER_VIEW)
}

/// Restores the terminal when dropped.
struct TerminalGuard;

impl TerminalGuard {
  fn new() -> std::io::Result<TerminalGuard> {
    terminal::enable_raw_mode()?;
    let guard = TerminalGuard;
    execute!(std::io::stdout(), EnterAlternateScreen)?;
    Ok(guard)
  }
}

impl Drop for TerminalGuard {
  fn drop(&mut self) {
    let _ = execute!(std::io::stdout(), SetAttribute(Attribute::Reset), Show, LeaveAlternateScreen);
    let _ = terminal::disable_raw_mode();
  }
}

/// Draws only the lines that changed.
fn show(screen: &Screen, previous: Option<&Screen>) -> std::io::Result<()> {
  let mut out = std::io::BufWriter::new(std::io::stdout());
  queue!(out, Hide)?;
  let previous = previous.filter(|p| (p.width, p.height) == (screen.width, screen.height));
  if previous.is_none() {
    queue!(out, Clear(ClearType::All))?;
  }
  for y in 0 .. screen.height {
    let row = screen.row(y);
    if previous.map_or(false, |p| p.row(y) == row) {
      continue;
    }
    queue!(out, MoveTo(0, y as u16))?;
    let mut current = None;
    for (ch, style) in row {
      if current != Some(*style) {
        queue!(out, SetAttribute(Attribute::Reset))?;
        for (is_on, attribute) in [(style.bold, Attribute::Bold), (style.dim, Attribute::Dim), (style.reverse, Attribute::Reverse)] {
          if is_on {
            queue!(out, SetAttribute(attribute))?;
          }
        }
        current = Some(*style);
      }
      queue!(out, Print(ch))?;
    }
    queue!(out, SetAttribute(Attribute::Reset))?;
  }
  if let Some((x, y)) = screen.cursor {
    queue!(out, MoveTo(x as u16, y as u16), Show)?;
  }
  out.flush()
}

fn run(editor: &mut Editor) -> std::io::Result<()> {
  let _guard = TerminalGuard::new()?;
  let mut previous: Option<Screen> = None;
  while !editor.is_done {
    let (width, height) = terminal::size()?;
    let screen = editor.draw(width as usize, height as usize);
    show(&screen, previous.as_ref())?;
    previous = Some(screen);
    match event::read()? {
      Event::Key(key) if key.kind != KeyEventKind::Release => editor.handle_key(key),
      // The terminal may have lost part of the picture
      Event::Resize(_, _) => previous = None,
      _ => ()
    }
  }
  Ok(())
}

fn open(path: Option<&Path>, default_layout: Option<&str>) -> Result<Editor, String> {
  let exists = path.map_or(false, |p| p.exists());
  let (source, name) = match (path, default_layout) {
    (Some(path), Some(_)) if exists => {
      return Err(format!("Error: {} already exists. To edit it, leave out --default-layout. To start again from a builtin layout, choose another file.", path.display()));
    },
    (Some(path), None) if exists => {
      let source = std::fs::read_to_string(path).map_err(|e| format!("Error reading {}: {}", path.display(), e))?;
      (source, path.display().to_string())
    },
    (_, Some(name)) => match crate::default_fancy_layouts::DEFAULT_LAYOUTS.get(name) {
      None => return Err(format!("Error: no builtin layout named {}", name)),
      Some(source) => (format!("{}\n", source), name.to_string())
    },
    (_, None) => (EMPTY_LAYOUT.to_string(), "empty layout".to_string())
  };
  let layout = EditableLayout::parse(&source).map_err(|e| format!("Error in {}: {}", name, e))?;
  Ok(Editor::new(layout, path.map(|p| p.to_path_buf())))
}

/// Edits the layout in the file `path`, which doesn't have to exist yet.
pub fn edit_layout(path: Option<&str>, default_layout: Option<&str>) -> Result<(), String> {
  let mut editor = open(path.map(Path::new), default_layout)?;
  if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
    return Err("Error: edit-layout must be run in a terminal".to_string());
  }

  // Otherwise the message would disappear along with the alternate screen
  let default_hook = std::panic::take_hook();
  std::panic::set_hook(Box::new(move |info| {
    drop(TerminalGuard);
    default_hook(info);
  }));
  run(&mut editor).map_err(|e| format!("Error using the terminal: {}", e))?;

  if let (true, Some(path)) = (editor.has_saved, &editor.path) {
    println!("Saved {}. To use it, run:", path.display());
    println!("  totalmapper remap --layout-file {} --all-keyboards", quote(&path.display().to_string()));
  }
  Ok(())
}

fn quote(path: &str) -> String {
  if path.chars().all(|c| c.is_ascii_alphanumeric() || "/._-~".contains(c)) {
    path.to_string()
  } else {
    format!("'{}'", path.replace('\'', "'\\''"))
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::layout_drawing::same_elements;

  fn editor(default_layout: Option<&str>) -> Editor {
    open(None, default_layout).unwrap()
  }

  fn press(editor: &mut Editor, key: Key) {
    editor.handle_key(KeyEvent::new(key, KeyModifiers::NONE));
  }

  fn control(editor: &mut Editor, ch: char) {
    editor.handle_key(KeyEvent::new(Key::Char(ch), KeyModifiers::CONTROL));
  }

  fn type_text(editor: &mut Editor, text: &str) {
    for ch in text.chars() {
      press(editor, Key::Char(ch));
    }
  }

  fn select(editor: &mut Editor, modifiers: &[&str], key: KeyCode) {
    editor.set_modifiers(modifiers.iter().map(|m| parse_modifier_name(m).unwrap()).collect());
    editor.view = find_view(key);
    editor.selected[editor.view] = key;
  }

  fn lines(editor: &Editor) -> Vec<String> {
    let screen = editor.draw(MIN_WIDTH, MIN_HEIGHT);
    (0 .. screen.height).map(|y| screen.row(y).iter().map(|(ch, _)| *ch).collect::<String>().trim_end().to_string()).collect()
  }

  fn assert_shows(editor: &Editor, text: &str) {
    let lines = lines(editor).join("\n");
    assert!(lines.contains(text), "{:?} is not in:\n{}", text, lines);
  }

  fn temp_file(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("totalmapper-editor-test-{}-{}", std::process::id(), name));
    let _ = std::fs::remove_file(&path);
    path
  }

  #[test]
  fn shows_the_letters_first() {
    let expected = r#"
 new layout
You are viewing the layer with the following modifiers: CAPSLOCK
  [ ] @shift  [ ] @ctrl  [ ] LEFTALT  [ ] RIGHTALT  [ ] LEFTMETA  [x] CAPSLOCK
  [ ] TAB  other...
Select and deselect modifiers above to view a different layer (arrows, Space)
Select region of keyboard to edit (arrows):
 [Letters]  F keys   Navigation   Numpad   Space row   Other
┌`───┬1───┬2───┬3───┬4───┬5───┬6───┬7───┬8───┬9───┬0───┬-───┬=───┬Backspace┐
│    │    │    │    │    │    │    │    │    │    │    │    │    │         │
│    │    │    │    │    │    │    │    │    │    │    │    │    │         │
├Tab─┴──┬Q┴──┬W┴──┬E┴──┬R┴──┬T┴──┬Y┴──┬U┴──┬I┴──┬O┴──┬P┴──┬[┴──┬]┴──┬\─────┤
│       │    │    │    │    │    │    │    │    │    │    │    │    │      │
│       │    │    │    │    │    │    │PgUp│ Up │    │    │    │    │      │
├CapsLock┬A──┴┬S──┴┬D──┴┬F──┴┬G──┴┬H──┴┬J──┴┬K──┴┬L──┴┬;──┴┬'──┴┬Enter─────┤
│        │    │    │    │    │    │    │    │    │    │    │    │          │
│########│    │    │    │    │    │Home│Left│Down│Rght│End │    │          │
├Shift───┴─┬Z─┴─┬X─┴─┬C─┴─┬V─┴─┬B─┴─┬N─┴─┬M─┴─┬,─┴─┬.─┴─┬/─┴─┬Shift────────┤
│          │    │    │    │    │    │Ctrl│    │Ctrl│    │    │             │
│          │    │    │    │    │    │Left│PgDn│Rght│    │    │             │
└──────────┴────┴────┴────┴────┴────┴────┴────┴────┴────┴────┴─────────────┘
Current mapping: pressing CAPSLOCK N types LEFTCTRL LEFT
  { "from": ["CAPSLOCK", "N"], "to": ["LEFTCTRL", "LEFT"] }

Type to edit | Del Clear | Ctrl+Z Undo | Ctrl+S Save | Ctrl+Q Quit"#;
    let mut editor = editor(Some("caps-for-movement"));
    select(&mut editor, &["CAPSLOCK"], N);
    assert_eq!(format!("\n{}", lines(&editor).join("\n")), expected);
  }

  #[test]
  fn builds_a_layout_and_saves_it() {
    let path = temp_file("new.json");
    let mut editor = open(Some(&path), None).unwrap();
    // Up to the modifiers, and turn on CAPSLOCK
    editor.selected[0] = K1;
    press(&mut editor, Key::Up);
    press(&mut editor, Key::Up);
    assert_eq!(editor.focus, Focus::Modifiers);
    for _ in 0 .. 5 {
      press(&mut editor, Key::Right);
    }
    press(&mut editor, Key::Char(' '));
    press(&mut editor, Key::Down);
    press(&mut editor, Key::Down);
    assert_eq!(editor.focus, Focus::Keys);
    assert_shows(&editor, "You are viewing the layer with the following modifiers: CAPSLOCK");
    select(&mut editor, &["CAPSLOCK"], Q);

    type_text(&mut editor, "esc");
    press(&mut editor, Key::Enter);
    assert_shows(&editor, "CAPSLOCK alone now does nothing");
    press(&mut editor, Key::Right);
    type_text(&mut editor, "ctrl lef");
    press(&mut editor, Key::Enter);
    assert_shows(&editor, "Current mapping: pressing CAPSLOCK W types LEFTCTRL LEFT");
    assert_shows(&editor, "(not saved)");

    control(&mut editor, 's');
    assert!(!editor.is_modified());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), r#"{
  "mappings": [
    { "from": "CAPSLOCK", "to": [] },
    { "from": ["CAPSLOCK", "Q"], "to": "ESC" },
    { "from": ["CAPSLOCK", "W"], "to": ["LEFTCTRL", "LEFT"] }
  ]
}
"#);
    control(&mut editor, 'q');
    assert!(editor.is_done);
    assert!(open(Some(&path), Some("super-dvorak")).is_err());
    assert_eq!(open(Some(&path), None).unwrap().layout().text(), editor.layout().text());
    std::fs::remove_file(&path).unwrap();
  }

  #[test]
  fn clears_and_undoes() {
    let mut editor = editor(Some("caps-for-movement"));
    let original = editor.layout().text();
    select(&mut editor, &["CAPSLOCK"], Q);
    control(&mut editor, 'f');
    type_text(&mut editor, "j");
    press(&mut editor, Key::Enter);
    assert_shows(&editor, "pressing CAPSLOCK J types LEFT");
    press(&mut editor, Key::Delete);
    assert_shows(&editor, "Current mapping: none for CAPSLOCK J");
    control(&mut editor, 'z');
    assert_eq!(editor.layout().text(), original);
    control(&mut editor, 'y');
    assert_shows(&editor, "Current mapping: none for CAPSLOCK J");
    control(&mut editor, 'z');
    // Emptying the code clears too
    press(&mut editor, Key::Enter);
    for _ in 0 .. 4 {
      press(&mut editor, Key::Backspace);
    }
    press(&mut editor, Key::Enter);
    assert_shows(&editor, "Current mapping: none for CAPSLOCK J");
  }

  #[test]
  fn opening_and_accepting_a_code_changes_nothing() {
    for name in crate::default_fancy_layouts::DEFAULT_LAYOUTS.keys() {
      let mut editor = editor(Some(name));
      for modifiers in editor.layout().layers() {
        editor.set_modifiers(modifiers);
        for key in crate::key_codes::get_all_keyboard_key_codes() {
          editor.view = find_view(key);
          editor.selected[editor.view] = key;
          if let Cell::Mapped { .. } = editor.layout().cell(&editor.modifiers, key) {
            press(&mut editor, Key::Enter);
            let text = editor.prompt.as_ref().unwrap().parts.join(" ");
            assert!(text.is_empty() || parse_code(&text, &editor.modifiers).is_ok(), "{}: {}", name, text);
            press(&mut editor, if text.is_empty() { Key::Esc } else { Key::Enter });
            assert!(editor.prompt.is_none());
          }
        }
      }
      assert!(!editor.is_modified());
    }
  }

  #[test]
  fn asks_before_losing_changes() {
    let mut editor = editor(None);
    type_text(&mut editor, "x");
    press(&mut editor, Key::Enter);
    control(&mut editor, 'q');
    assert_shows(&editor, "Save before quitting?");
    press(&mut editor, Key::Esc);
    assert!(!editor.is_done);

    // Without a file, it asks for a name, and doesn't overwrite anything
    let path = temp_file("save-as.json");
    std::fs::write(&path, "mine").unwrap();
    control(&mut editor, 'q');
    press(&mut editor, Key::Char('y'));
    type_text(&mut editor, path.to_str().unwrap());
    press(&mut editor, Key::Enter);
    assert!(!editor.is_done);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "mine");
    type_text(&mut editor, "2");
    press(&mut editor, Key::Enter);
    assert!(editor.is_done);
    let path2 = PathBuf::from(format!("{}2", path.display()));
    assert_eq!(std::fs::read_to_string(&path2).unwrap(), editor.layout().text());
    std::fs::remove_file(&path).unwrap();
    std::fs::remove_file(&path2).unwrap();

    let mut editor = open(None, None).unwrap();
    type_text(&mut editor, "x");
    press(&mut editor, Key::Enter);
    control(&mut editor, 'q');
    press(&mut editor, Key::Char('n'));
    assert!(editor.is_done && !editor.has_saved);
  }

  #[test]
  fn defines_an_alias_and_uses_it() {
    let mut editor = editor(None);
    control(&mut editor, 'f');
    type_text(&mut editor, "capslock");
    press(&mut editor, Key::Enter);
    type_text(&mut editor, "@symbol");
    press(&mut editor, Key::Enter);
    assert_shows(&editor, "[ ] @symbol");
    editor.set_modifiers(vec![Modifier::Alias("@symbol".to_string())]);
    editor.selected[0] = A;
    type_text(&mut editor, "=");
    press(&mut editor, Key::Enter);
    assert_shows(&editor, "pressing @symbol A types EQUAL (= in US keyboard layout)");

    // The alias can't be removed while it is used
    editor.set_modifiers(vec![]);
    editor.selected[0] = CAPSLOCK;
    press(&mut editor, Key::Delete);
    assert_shows(&editor, "Other mappings still use @symbol");
    assert_shows(&editor, "pressing CAPSLOCK turns on the modifier @symbol");
  }

  #[test]
  fn does_not_hold_the_same_key_twice() {
    let mut editor = editor(None);
    editor.toggle_modifier(&Modifier::Alias("@shift".to_string()));
    editor.accept_modifier("leftshift").unwrap();
    assert_eq!(editor.modifiers, vec![Modifier::Key(LEFTSHIFT)]);
    assert!(editor.accept_modifier("@nope").is_err());
  }

  #[test]
  fn every_key_can_be_reached() {
    let mut editor = editor(None);
    for view in 0 .. 5 {
      editor.view = view;
      let keys: Vec<KeyCode> = editor.rows().into_iter().flatten().filter_map(|(k, _)| k).collect();
      let mut reached = vec![editor.key()];
      let mut i = 0;
      while i < reached.len() {
        for direction in [Key::Left, Key::Right, Key::Up, Key::Down] {
          editor.selected[view] = reached[i];
          editor.focus = Focus::Keys;
          press(&mut editor, direction);
          if !reached.contains(&editor.key()) {
            reached.push(editor.key());
          }
        }
        i += 1;
      }
      assert!(same_elements(&reached, &keys), "{}", VIEW_NAMES[view]);
    }
  }

  #[test]
  fn keys_outside_the_other_views_can_be_added() {
    let mut editor = editor(None);
    for key in ["f13", "f14", "f15", "mute"] {
      control(&mut editor, 'f');
      type_text(&mut editor, key);
      press(&mut editor, Key::Enter);
      type_text(&mut editor, "a");
      press(&mut editor, Key::Enter);
    }
    assert_eq!(editor.other_keys().len(), 5);
    assert_shows(&editor, "pressing MUTE types A");
  }

  #[test]
  fn text_fits_the_minimum_size() {
    let mut editor = editor(Some("super-dvorak"));
    for view in 0 .. VIEW_NAMES.len() {
      editor.view = view;
      for focus in [Focus::Keys, Focus::Modifiers, Focus::Views] {
        editor.focus = focus;
        // Text that would be cut off is longer here
        let wide = editor.draw(400, MIN_HEIGHT);
        for y in 1 .. MIN_HEIGHT {
          let line: String = wide.row(y).iter().map(|(ch, _)| *ch).collect();
          if !line.starts_with("  ") {
            assert!(line.trim_end().chars().count() <= MIN_WIDTH, "{}", line);
          }
        }
      }
    }
    editor.draw(10, 2);
    editor.draw(0, 0);
  }

  fn typed(editor: &Editor) -> String {
    editor.prompt.as_ref().unwrap().parts.join(" ")
  }

  fn suggested(editor: &Editor) -> Vec<String> {
    editor.suggestions().into_iter().map(|s| s.text).collect()
  }

  #[test]
  fn tab_adds_another_key() {
    let mut editor = editor(None);
    type_text(&mut editor, "rightsh");
    press(&mut editor, Key::Tab);
    assert_eq!(typed(&editor), "RIGHTSHIFT ");
    assert_shows(&editor, "Type another key");
    // Nothing to separate yet
    press(&mut editor, Key::Tab);
    type_text(&mut editor, "ctrl left");
    press(&mut editor, Key::Enter);
    assert_eq!(editor.layout().entry_text(0), r#"{ "from": "Q", "to": ["RIGHTSHIFT", "LEFTCTRL", "LEFT"] }"#);
    assert_shows(&editor, "pressing Q types RIGHTSHIFT LEFTCTRL LEFT");
  }

  #[test]
  fn tab_and_enter_take_only_suggestions() {
    let mut editor = editor(None);
    // `shift` could be used as it is, but it isn't one of the suggestions
    type_text(&mut editor, "o");
    press(&mut editor, Key::Tab);
    type_text(&mut editor, "shift");
    press(&mut editor, Key::Tab);
    assert_eq!(typed(&editor), "o LEFTSHIFT ");
    press(&mut editor, Key::Esc);

    for text in ["nonsense", "o+shift"] {
      type_text(&mut editor, text);
      for key in [Key::Tab, Key::Left, Key::Right, Key::Enter] {
        press(&mut editor, key);
        assert_eq!(typed(&editor), text);
        assert_shows(&editor, "Nothing is named");
      }
      press(&mut editor, Key::Esc);
    }
    // Nothing can follow these
    for text in ["<", "none", "@shift", "@new"] {
      type_text(&mut editor, text);
      press(&mut editor, Key::Tab);
      assert_eq!(typed(&editor), text);
      assert!(editor.prompt.as_ref().unwrap().error.is_some());
      press(&mut editor, Key::Esc);
    }
    assert!(!editor.is_modified());
  }

  #[test]
  fn explains_an_alias_that_does_not_fit() {
    let mut editor = editor(None);
    let explanation = "layer selected by @shift. Leave";
    type_text(&mut editor, "@shift");
    press(&mut editor, Key::Tab);
    assert_shows(&editor, explanation);
    assert_shows(&editor, "shift key.");
    press(&mut editor, Key::Esc);
    type_text(&mut editor, "o @shift");
    press(&mut editor, Key::Enter);
    assert_shows(&editor, explanation);
    // By itself, it is accepted
    press(&mut editor, Key::Esc);
    type_text(&mut editor, "@shift");
    press(&mut editor, Key::Enter);
    assert_shows(&editor, "pressing Q turns on the modifier @shift");
  }

  #[test]
  fn steps_through_the_suggestions() {
    let mut editor = editor(None);
    type_text(&mut editor, "shi");
    assert_eq!(suggested(&editor)[.. 3], ["LEFTSHIFT", "@shift", "RIGHTSHIFT"]);
    press(&mut editor, Key::Down);
    press(&mut editor, Key::Down);
    assert_shows(&editor, "= RIGHTSHIFT");
    press(&mut editor, Key::Left);
    assert_shows(&editor, "= turns on the modifier @shift");
    press(&mut editor, Key::Right);
    press(&mut editor, Key::Tab);
    assert_eq!(typed(&editor), "RIGHTSHIFT ");
    // Around the end, and with the selected one always in view
    type_text(&mut editor, "a");
    press(&mut editor, Key::Up);
    let last = suggested(&editor).pop().unwrap();
    assert_shows(&editor, &format!(" {}", last));
    press(&mut editor, Key::Enter);
    assert!(editor.layout().entry_text(0).contains(&last));
  }

  #[test]
  fn suggests_aliases_where_they_can_be_used() {
    let mut editor = editor(Some("super-dvorak"));
    select(&mut editor, &[], F1);
    type_text(&mut editor, "symb");
    assert_eq!(suggested(&editor), ["@symbol"]);
    press(&mut editor, Key::Esc);
    // Only a new name is marked as new
    type_text(&mut editor, "@symbo");
    assert_eq!(suggested(&editor), ["@symbol", "@symbo"]);
    assert_shows(&editor, " @symbo (new modifier)");
    press(&mut editor, Key::Esc);

    // As part of a code, only the modifiers that are held
    select(&mut editor, &["@shift"], F1);
    type_text(&mut editor, "symb");
    assert!(suggested(&editor).is_empty());
    press(&mut editor, Key::Esc);
    type_text(&mut editor, "shift left");
    press(&mut editor, Key::Enter);
    assert_shows(&editor, r#""to": ["@shift", "LEFT"]"#);
  }

  #[test]
  fn arrows_move_between_the_keys() {
    let mut editor = editor(None);
    type_text(&mut editor, "o");
    press(&mut editor, Key::Tab);
    press(&mut editor, Key::Left);
    assert_eq!(typed(&editor), " o");
    press(&mut editor, Key::Left);
    assert_eq!(typed(&editor), " o");
    type_text(&mut editor, "alt");
    press(&mut editor, Key::Tab);
    assert_eq!(typed(&editor), "LEFTALT  o");
    press(&mut editor, Key::Left);
    assert_eq!(typed(&editor), " LEFTALT o");
    type_text(&mut editor, "ctrl");
    press(&mut editor, Key::Tab);
    for _ in 0 .. 3 {
      press(&mut editor, Key::Right);
    }
    assert_eq!(typed(&editor), "LEFTCTRL LEFTALT o ");
    // Goes on with the key before
    press(&mut editor, Key::Backspace);
    press(&mut editor, Key::Backspace);
    type_text(&mut editor, "p");
    press(&mut editor, Key::Enter);
    assert_eq!(editor.layout().entry_text(0), r#"{ "from": "Q", "to": ["LEFTCTRL", "LEFTALT", "P"] }"#);
  }

  #[test]
  fn offers_to_put_the_modifiers_first() {
    let mut editor = editor(None);
    type_text(&mut editor, "o shift");
    assert_shows(&editor, "= O LEFTSHIFT   Swap to put LEFTSHIFT first: F3");
    press(&mut editor, Key::F(3));
    assert_eq!(typed(&editor), "LEFTSHIFT o");
    assert!(!lines(&editor).join("").contains("Swap"));
    press(&mut editor, Key::Enter);
    assert_shows(&editor, "pressing Q types LEFTSHIFT O");
    // The other order is allowed
    type_text(&mut editor, "o shift");
    press(&mut editor, Key::Enter);
    assert_shows(&editor, "pressing Q types O LEFTSHIFT");
  }

  #[test]
  fn separates_the_sections_if_there_is_room() {
    let editor = editor(None);
    let is_blank = |height: usize| -> Vec<usize> {
      let screen = editor.draw(MIN_WIDTH, height);
      (0 .. 12).filter(|y| screen.row(*y).iter().all(|(ch, _)| *ch == ' ')).collect()
    };
    assert_eq!(is_blank(24), Vec::<usize>::new());
    assert_eq!(is_blank(25), vec![5]);
    assert_eq!(is_blank(27), vec![2, 6, 9]);
    assert_eq!(is_blank(60), vec![2, 6, 9]);
  }

  #[test]
  fn escape_cancels_or_quits() {
    let mut editor = editor(None);
    type_text(&mut editor, "x");
    press(&mut editor, Key::Esc);
    assert!(editor.prompt.is_none() && !editor.is_quitting);
    for focus in [Focus::Keys, Focus::Views, Focus::Modifiers] {
      editor.focus = focus;
      press(&mut editor, Key::Esc);
      assert_shows(&editor, "Quit?  y Quit");
      press(&mut editor, Key::Esc);
      assert!(!editor.is_quitting && !editor.is_done);
    }
    press(&mut editor, Key::Esc);
    press(&mut editor, Key::Char('y'));
    assert!(editor.is_done && !editor.has_saved);
  }

  #[test]
  fn every_region_fits_the_minimum_size() {
    let mut editor = editor(Some("super-dvorak"));
    for key in VIEWS.iter().flatten().flatten().filter_map(|(k, _)| *k) {
      select(&mut editor, &[], key);
      let screen = lines(&editor);
      let bottom = screen.iter().rposition(|l| l.contains('┘')).unwrap();
      assert!(bottom < MIN_HEIGHT - 1 - DETAILS_HEIGHT);
      let rows = screen.iter().filter(|l| l.starts_with(&['┌', '├'][..])).count();
      assert_eq!(rows, editor.rows().len(), "{}", screen.join("\n"));
    }
  }

  #[test]
  fn plus_is_just_a_character() {
    let mut editor = editor(None);
    type_text(&mut editor, "+");
    assert_shows(&editor, "= LEFTSHIFT EQUAL");
    press(&mut editor, Key::Enter);
    assert_shows(&editor, "(+ in US keyboard layout)");
    type_text(&mut editor, "ctrl +");
    press(&mut editor, Key::Enter);
    assert_shows(&editor, "pressing Q types LEFTCTRL LEFTSHIFT EQUAL");
    type_text(&mut editor, "ctrl+left");
    press(&mut editor, Key::Enter);
    assert_shows(&editor, "Put a space between keys");
  }

  #[test]
  fn the_space_bar_separates_keys_or_types_a_space() {
    let mut editor = editor(None);
    type_text(&mut editor, "ctrl ");
    assert_shows(&editor, "Q: LEFTCTRL ____");
    press(&mut editor, Key::Left);
    assert_shows(&editor, "Q: ____ LEFTCTRL");
    press(&mut editor, Key::Esc);
    // An extra space does no harm
    type_text(&mut editor, "ctrl  left");
    press(&mut editor, Key::Enter);
    assert_shows(&editor, "types LEFTCTRL LEFT");
    type_text(&mut editor, " ");
    press(&mut editor, Key::Enter);
    assert_shows(&editor, "types SPACE");
  }

  #[test]
  fn points_out_the_typical_menu_key() {
    let mut editor = editor(None);
    for name in ["menu", "context_menu"] {
      type_text(&mut editor, name);
      assert_shows(&editor, &format!("= {}   {}", name.to_uppercase(), MENU_NOTE));
      press(&mut editor, Key::Enter);
      assert_shows(&editor, &format!("types {}", name.to_uppercase()));
      assert_shows(&editor, MENU_NOTE);
    }
    type_text(&mut editor, "menu");
    assert_eq!(suggested(&editor)[.. 2], ["MENU", "COMPOSE"]);
    press(&mut editor, Key::Right);
    assert!(!lines(&editor).join("").contains(MENU_NOTE));
    press(&mut editor, Key::Enter);
    assert_shows(&editor, "types COMPOSE");
    assert!(!lines(&editor).join("").contains(MENU_NOTE));

    // Also when looking for a key
    control(&mut editor, 'f');
    type_text(&mut editor, "menu");
    assert_shows(&editor, MENU_NOTE);
  }

  #[test]
  fn f4_makes_a_sequence() {
    let mut editor = editor(Some("super-dvorak"));
    select(&mut editor, &["@symbol"], RIGHTBRACE);
    assert_shows(&editor, "pressing @symbol RIGHTBRACE types DOT, then DOT, then DOT");
    // Opening it and leaving it as it is
    press(&mut editor, Key::Enter);
    assert_shows(&editor, "@symbol RIGHTBRACE: . → . → .");
    assert_shows(&editor, "= DOT, then DOT, then DOT");
    press(&mut editor, Key::Enter);
    assert!(!editor.is_modified());

    select(&mut editor, &[], F1);
    type_text(&mut editor, "ctrl x");
    press(&mut editor, Key::F(4));
    assert_shows(&editor, "F1: LEFTCTRL x → ____");
    assert_shows(&editor, "one after another");
    // The same key can be in several steps
    type_text(&mut editor, "ctrl x");
    press(&mut editor, Key::F(4));
    type_text(&mut editor, "<");
    assert_shows(&editor, "= LEFTCTRL X, then LEFTCTRL X, then LEFTSHIFT COMMA");
    press(&mut editor, Key::Enter);
    assert!(editor.layout().text().contains(r#""to": {"sequence": [["LEFTCTRL", "X"], ["LEFTCTRL", "X"], ["LEFTSHIFT", "COMMA"]]}"#));
    // An ordinary code replaces all of it
    type_text(&mut editor, "a");
    press(&mut editor, Key::Enter);
    assert_shows(&editor, r#"{ "from": "F1", "to": "A" }"#);
  }

  #[test]
  fn a_divider_can_be_removed() {
    let mut editor = editor(None);
    for key in [Key::F(4), Key::Backspace] {
      type_text(&mut editor, "a");
      press(&mut editor, Key::F(4));
      assert_eq!(typed(&editor), "a → ");
      press(&mut editor, key);
      assert_eq!(typed(&editor), "a ");
      press(&mut editor, Key::F(4));
      assert_eq!(typed(&editor), "a → ");
      type_text(&mut editor, "b");
      press(&mut editor, Key::Esc);
    }

    type_text(&mut editor, "a b");
    press(&mut editor, Key::Enter);
    press(&mut editor, Key::Enter);
    press(&mut editor, Key::Tab);
    press(&mut editor, Key::Left);
    assert_eq!(typed(&editor), "A  B");
    press(&mut editor, Key::F(4));
    assert_eq!(typed(&editor), "A →  B");
    press(&mut editor, Key::Left);
    assert_eq!(typed(&editor), "A  → B");
    press(&mut editor, Key::Right);
    assert_eq!(typed(&editor), "A →  B");
    press(&mut editor, Key::Left);
    press(&mut editor, Key::F(4));
    assert_eq!(typed(&editor), "A  B");
    press(&mut editor, Key::Enter);
    assert_eq!(editor.layout().entry_text(0), r#"{ "from": "Q", "to": ["A", "B"] }"#);
  }

  #[test]
  fn steps_without_keys_are_left_out() {
    let mut editor = editor(None);
    // Nothing to divide yet
    press(&mut editor, Key::Enter);
    press(&mut editor, Key::F(4));
    assert_eq!(typed(&editor), "");
    assert_shows(&editor, "First type the key");
    type_text(&mut editor, "a");
    press(&mut editor, Key::F(4));
    type_text(&mut editor, "b");
    press(&mut editor, Key::F(4));
    type_text(&mut editor, "c");
    press(&mut editor, Key::Tab);
    for _ in 0 .. 3 {
      press(&mut editor, Key::Left);
    }
    assert_eq!(typed(&editor), "a →  b → c");
    press(&mut editor, Key::Right);
    press(&mut editor, Key::Backspace);
    press(&mut editor, Key::Backspace);
    assert_eq!(typed(&editor), "a →  → c");
    press(&mut editor, Key::Right);
    assert_eq!(typed(&editor), "a →  c");
    press(&mut editor, Key::Enter);
    assert_eq!(editor.layout().entry_text(0), r#"{ "from": "Q", "to": {"sequence": ["A", "C"]} }"#);
    // A divider at the end does nothing
    type_text(&mut editor, "a");
    press(&mut editor, Key::F(4));
    press(&mut editor, Key::Enter);
    assert_eq!(editor.layout().entry_text(0), r#"{ "from": "Q", "to": "A" }"#);
  }

  #[test]
  fn only_keys_can_be_in_a_sequence() {
    let mut editor = editor(None);
    for text in ["none", "@new"] {
      type_text(&mut editor, text);
      press(&mut editor, Key::F(4));
      assert_eq!(typed(&editor), text);
      assert_shows(&editor, "can't be part of a sequence");
      press(&mut editor, Key::Esc);
    }
    type_text(&mut editor, "a");
    press(&mut editor, Key::F(4));
    type_text(&mut editor, "none");
    assert!(!suggested(&editor).contains(&"none".to_string()));
    press(&mut editor, Key::Esc);
    // Swapping stays within the step
    type_text(&mut editor, "a");
    press(&mut editor, Key::F(4));
    type_text(&mut editor, "o shift");
    press(&mut editor, Key::F(3));
    assert_eq!(typed(&editor), "a → LEFTSHIFT o");
  }

  #[test]
  fn help_for_sequences_fits_the_minimum_size() {
    let mut editor = editor(None);
    let check = |editor: &Editor| {
      let wide = editor.draw(400, MIN_HEIGHT);
      for y in MIN_HEIGHT - DETAILS_HEIGHT .. MIN_HEIGHT {
        let line: String = wide.row(y).iter().map(|(ch, _)| *ch).collect();
        assert!(line.trim_end().chars().count() <= MIN_WIDTH, "{}", line);
      }
    };
    type_text(&mut editor, "f24");
    check(&editor);
    press(&mut editor, Key::Tab);
    check(&editor);
    press(&mut editor, Key::F(4));
    check(&editor);
  }
}
