//! Строка ввода: текст, курсор в любом месте, «выделено всё». Без Windows — проверяется тестами.

#[derive(Clone, Debug, Default)]
pub struct Field {
    pub text: String,
    /// Курсор: номер символа (не байта).
    pub caret: usize,
    /// Выделен весь текст: ввод заменяет его.
    pub all: bool,
}

impl std::ops::Deref for Field {
    type Target = str;
    fn deref(&self) -> &str {
        &self.text
    }
}

impl Field {
    pub fn new(text: impl Into<String>) -> Field {
        let text = text.into();
        let caret = text.chars().count();
        Field { text, caret, all: false }
    }

    pub fn len(&self) -> usize {
        self.text.chars().count()
    }

    fn byte(&self, ch: usize) -> usize {
        self.text.char_indices().nth(ch).map(|(b, _)| b).unwrap_or(self.text.len())
    }

    pub fn clear(&mut self) {
        self.text.clear();
        self.caret = 0;
        self.all = false;
    }

    /// Текст до курсора — по его ширине рисуется курсор.
    pub fn before_caret(&self) -> &str {
        &self.text[..self.byte(self.caret)]
    }

    fn take_all(&mut self) -> bool {
        if self.all {
            self.clear();
            true
        } else {
            false
        }
    }

    pub fn insert(&mut self, s: &str) {
        self.take_all();
        let at = self.byte(self.caret);
        self.text.insert_str(at, s);
        self.caret += s.chars().count();
    }

    pub fn backspace(&mut self, word: bool) {
        if self.take_all() || self.caret == 0 {
            return;
        }
        let end = self.byte(self.caret);
        let start = if word {
            // Слово целиком: пробелы перед курсором и слово до них.
            let head: Vec<char> = self.text[..end].chars().collect();
            let mut i = head.len();
            while i > 0 && head[i - 1].is_whitespace() {
                i -= 1;
            }
            while i > 0 && !head[i - 1].is_whitespace() {
                i -= 1;
            }
            i
        } else {
            self.caret - 1
        };
        let sb = self.byte(start);
        self.text.replace_range(sb..end, "");
        self.caret = start;
    }

    pub fn delete(&mut self) {
        if self.take_all() || self.caret >= self.len() {
            return;
        }
        let (a, b) = (self.byte(self.caret), self.byte(self.caret + 1));
        self.text.replace_range(a..b, "");
    }

    pub fn left(&mut self) {
        if self.all {
            self.all = false;
            self.caret = 0;
        } else {
            self.caret = self.caret.saturating_sub(1);
        }
    }

    pub fn right(&mut self) {
        if self.all {
            self.all = false;
            self.caret = self.len();
        } else {
            self.caret = (self.caret + 1).min(self.len());
        }
    }

    pub fn home(&mut self) {
        self.all = false;
        self.caret = 0;
    }

    pub fn end(&mut self) {
        self.all = false;
        self.caret = self.len();
    }

    pub fn select_all(&mut self) {
        self.all = !self.text.is_empty();
        self.caret = self.len();
    }

    /// Курсор у точки `x` (от начала текста): `width(n)` — ширина первых n символов.
    pub fn place(&mut self, x: f32, width: impl Fn(&str) -> f32) {
        self.all = false;
        let n = self.len();
        let mut best = (0usize, f32::MAX);
        for i in 0..=n {
            let w = width(&self.text[..self.byte(i)]);
            let d = (w - x).abs();
            if d < best.1 {
                best = (i, d);
            }
            if w > x + 40.0 {
                break;
            }
        }
        self.caret = best.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_at_caret() {
        let mut f = Field::new("Привет мир");
        f.home();
        f.right();
        f.insert("x");
        assert_eq!(f.text, "Пxривет мир");
        f.end();
        f.backspace(true);
        assert_eq!(f.text, "Пxривет ");
        f.home();
        f.delete();
        assert_eq!(f.text, "xривет ");
        f.select_all();
        f.insert("a");
        assert_eq!((f.text.as_str(), f.caret), ("a", 1));
    }

    #[test]
    fn click_places_caret() {
        let mut f = Field::new("abcd");
        // Каждый символ шириной 10.
        f.place(21.0, |s| s.chars().count() as f32 * 10.0);
        assert_eq!(f.caret, 2);
        assert_eq!(f.before_caret(), "ab");
        f.place(-5.0, |s| s.len() as f32 * 10.0);
        assert_eq!(f.caret, 0);
    }
}
