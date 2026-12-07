//! Key and mouse events, as the app sees them.
//!
//! The terminal build (`tui` feature) uses crossterm's own types. Without it (the browser build, where crossterm
//! doesn't compile) look-alikes with the same names, fields and constructors stand in, so the app's code is the same
//! for both; a host turns its platform's events into these.

#[cfg(feature = "tui")]
pub use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

#[cfg(not(feature = "tui"))]
pub use own::*;

#[cfg(not(feature = "tui"))]
mod own {
    use std::ops::{BitOr, BitOrAssign};

    /// Modifier keys held (a small bit set, like crossterm's).
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
    pub struct KeyModifiers(u8);

    impl KeyModifiers {
        pub const NONE: Self = Self(0);
        pub const SHIFT: Self = Self(1);
        pub const CONTROL: Self = Self(2);
        pub const ALT: Self = Self(4);
        pub const SUPER: Self = Self(8);

        pub const fn empty() -> Self {
            Self::NONE
        }
        pub const fn is_empty(self) -> bool {
            self.0 == 0
        }
        /// All of `other` is held.
        pub const fn contains(self, other: Self) -> bool {
            self.0 & other.0 == other.0
        }
        /// Any of `other` is held.
        pub const fn intersects(self, other: Self) -> bool {
            self.0 & other.0 != 0
        }
        pub fn insert(&mut self, other: Self) {
            self.0 |= other.0;
        }
        pub fn remove(&mut self, other: Self) {
            self.0 &= !other.0;
        }
    }

    impl BitOr for KeyModifiers {
        type Output = Self;
        fn bitor(self, o: Self) -> Self {
            Self(self.0 | o.0)
        }
    }

    impl BitOrAssign for KeyModifiers {
        fn bitor_assign(&mut self, o: Self) {
            self.0 |= o.0;
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub enum KeyCode {
        Backspace,
        Enter,
        Left,
        Right,
        Up,
        Down,
        Home,
        End,
        PageUp,
        PageDown,
        Tab,
        BackTab,
        Delete,
        Insert,
        F(u8),
        Char(char),
        Null,
        Esc,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub enum KeyEventKind {
        Press,
        Repeat,
        Release,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub struct KeyEvent {
        pub code: KeyCode,
        pub modifiers: KeyModifiers,
        pub kind: KeyEventKind,
    }

    impl KeyEvent {
        pub const fn new(code: KeyCode, modifiers: KeyModifiers) -> Self {
            Self { code, modifiers, kind: KeyEventKind::Press }
        }
    }

    impl From<KeyCode> for KeyEvent {
        fn from(code: KeyCode) -> Self {
            Self::new(code, KeyModifiers::NONE)
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub enum MouseButton {
        Left,
        Right,
        Middle,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub enum MouseEventKind {
        Down(MouseButton),
        Up(MouseButton),
        Drag(MouseButton),
        Moved,
        ScrollDown,
        ScrollUp,
        ScrollLeft,
        ScrollRight,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub struct MouseEvent {
        pub kind: MouseEventKind,
        pub column: u16,
        pub row: u16,
        pub modifiers: KeyModifiers,
    }
}
