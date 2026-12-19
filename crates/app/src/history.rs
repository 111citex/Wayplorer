//! Back and forward, as in a browser.

use std::path::{Path, PathBuf};

/// Folders gone back and forward from.
#[derive(Default)]
pub struct History {
    back: Vec<PathBuf>,
    forward: Vec<PathBuf>,
}

impl History {
    /// Leaving `from` for somewhere new: it goes on the back list, and forward is forgotten.
    pub fn left(&mut self, from: &Path) {
        if self.back.last().map(PathBuf::as_path) != Some(from) {
            self.back.push(from.to_path_buf());
        }
        self.forward.clear();
    }

    /// Where Back goes from `now`, which forward then leads back to.
    pub fn back(&mut self, now: &Path) -> Option<PathBuf> {
        let to = self.back.pop()?;
        self.forward.push(now.to_path_buf());
        Some(to)
    }

    /// Where Forward goes from `now`.
    pub fn forward(&mut self, now: &Path) -> Option<PathBuf> {
        let to = self.forward.pop()?;
        self.back.push(now.to_path_buf());
        Some(to)
    }

    pub fn can_go_back(&self) -> bool {
        !self.back.is_empty()
    }

    pub fn can_go_forward(&self) -> bool {
        !self.forward.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn back_and_forward_as_in_a_browser() {
        let mut history = History::default();
        let (a, b, c, d) = (
            Path::new("/a"),
            Path::new("/b"),
            Path::new("/c"),
            Path::new("/d"),
        );
        assert!(!history.can_go_back());
        history.left(a);
        history.left(b); // now at c
        assert_eq!(history.back(c).as_deref(), Some(b));
        assert_eq!(history.back(b).as_deref(), Some(a));
        assert_eq!(history.back(a), None);
        assert_eq!(history.forward(a).as_deref(), Some(b));
        // Going somewhere new from b forgets forward.
        history.left(b); // now at d
        assert!(!history.can_go_forward());
        assert_eq!(history.back(d).as_deref(), Some(b));
    }
}
