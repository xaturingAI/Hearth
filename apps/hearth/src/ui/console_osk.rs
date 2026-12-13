//! On-screen keyboard for console mode: text entry with only a
//! controller (Nexus search, profile names). A physical keyboard types
//! into it too.
//!
//! Controller: d-pad/stick move, A/✕ types the key, B/○ deletes (closes
//! when empty), X/□ space, LB/RB shift, Start/Menu done.

use super::Action;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum For {
    NexusSearch,
    NewProfile,
    /// Text for a load order rule (note, file name, Bash Tag).
    Rule,
    NewGroup,
}

impl For {
    pub fn title(self) -> &'static str {
        match self {
            For::NexusSearch => "Search Nexus Mods",
            For::NewProfile => "Name the new profile",
            For::Rule => "Type it (Start when done)",
            For::NewGroup => "Name the new group",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Shift,
    Space,
    Back,
    Done,
}

const ROWS: [&str; 4] = ["1234567890", "qwertyuiop", "asdfghjkl'", "zxcvbnm-._"];
const SPECIAL: [Key; 4] = [Key::Shift, Key::Space, Key::Back, Key::Done];
const MAX: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Osk {
    pub purpose: For,
    pub text: String,
    pub row: usize,
    pub col: usize,
    pub shift: bool,
}

/// What a key press did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Typing,
    Done(String),
    Cancel,
}

impl Osk {
    pub fn new(purpose: For, text: String) -> Osk {
        Osk { purpose, text, row: 1, col: 0, shift: false }
    }

    /// Key rows as shown (letters follow shift).
    pub fn rows(&self) -> Vec<Vec<Key>> {
        let mut v: Vec<Vec<Key>> = ROWS.iter().map(|r| r.chars().map(|c| Key::Char(if self.shift { c.to_ascii_uppercase() } else { c })).collect()).collect();
        v.push(SPECIAL.to_vec());
        v
    }

    pub fn focused(&self) -> Key {
        self.rows()[self.row][self.col]
    }

    pub fn label(k: Key) -> String {
        match k {
            Key::Char(c) => c.to_string(),
            Key::Shift => "Shift".into(),
            Key::Space => "Space".into(),
            Key::Back => "Delete".into(),
            Key::Done => "Done".into(),
        }
    }

    /// Moves the focus (wraps around; columns map across rows of
    /// different widths by position).
    pub fn mv(&mut self, a: Action) {
        let rows = self.rows();
        let width = |r: usize| rows[r].len();
        match a {
            Action::Left => self.col = (self.col + width(self.row) - 1) % width(self.row),
            Action::Right => self.col = (self.col + 1) % width(self.row),
            Action::Up | Action::Down => {
                let n = rows.len();
                let to = if a == Action::Up { (self.row + n - 1) % n } else { (self.row + 1) % n };
                // Same relative position: centre of this key in the new row.
                let pos = (self.col as f32 + 0.5) / width(self.row) as f32;
                self.col = ((pos * width(to) as f32) as usize).min(width(to) - 1);
                self.row = to;
            }
            _ => {}
        }
    }

    pub fn type_str(&mut self, s: &str) {
        for c in s.chars().filter(|c| !c.is_control()) {
            if self.text.chars().count() < MAX {
                self.text.push(c);
            }
        }
    }

    pub fn back(&mut self) {
        self.text.pop();
    }

    /// Presses the focused key.
    pub fn press(&mut self) -> Outcome {
        match self.focused() {
            Key::Char(c) => {
                self.type_str(&c.to_string());
                // One capital, like phone keyboards.
                self.shift = false;
            }
            Key::Shift => self.shift = !self.shift,
            Key::Space => self.type_str(" "),
            Key::Back => self.back(),
            Key::Done => return Outcome::Done(self.text.trim().to_owned()),
        }
        Outcome::Typing
    }

    /// Controller/keyboard action while the keyboard is open.
    pub fn act(&mut self, a: Action) -> Outcome {
        match a {
            Action::Up | Action::Down | Action::Left | Action::Right => self.mv(a),
            Action::Confirm => return self.press(),
            Action::Back if self.text.is_empty() => return Outcome::Cancel,
            Action::Back => self.back(),
            Action::Manage => self.type_str(" "),
            Action::PageLeft | Action::PageRight => self.shift = !self.shift,
            Action::Menu => return Outcome::Done(self.text.trim().to_owned()),
            Action::Library | Action::Settings => {}
        }
        Outcome::Typing
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn types_with_a_controller() {
        let mut o = Osk::new(For::NexusSearch, String::new());
        assert_eq!(o.focused(), Key::Char('q'));
        // Shift, then "S", "k" ... via moves.
        o.act(Action::PageRight);
        o.mv(Action::Down); // a
        o.mv(Action::Right); // s
        assert_eq!(o.focused(), Key::Char('S'));
        o.act(Action::Confirm);
        assert_eq!(o.text, "S");
        assert!(!o.shift, "shift is for one letter");
        o.mv(Action::Right);
        o.mv(Action::Right);
        o.mv(Action::Right);
        o.mv(Action::Right);
        o.mv(Action::Right);
        o.mv(Action::Right); // k
        o.act(Action::Confirm);
        o.act(Action::Manage);
        o.type_str("UI");
        assert_eq!(o.text, "Sk UI");
        o.act(Action::Back);
        assert_eq!(o.text, "Sk U");
        // Wraps left from the first column; rows of 4 map by position.
        o.row = 3;
        o.col = 9;
        o.mv(Action::Down);
        assert_eq!(o.focused(), Key::Done);
        o.mv(Action::Down);
        assert_eq!((o.row, o.col), (0, 8));
        o.row = 4;
        o.col = 3;
        assert_eq!(o.press(), Outcome::Done("Sk U".into()));
        let mut e = Osk::new(For::NewProfile, String::new());
        assert_eq!(e.act(Action::Back), Outcome::Cancel);
        assert_eq!(e.act(Action::Menu), Outcome::Done(String::new()));
    }
}
