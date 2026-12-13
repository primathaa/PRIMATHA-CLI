//! Thinking visibility toggle and thinking-level state (low / medium / high).

use crate::config::ThinkingLevel;

#[derive(Debug, Clone)]
pub struct ThinkingState {
    pub level: ThinkingLevel,
    /// Whether the "Thinking" pane/blocks are shown (default: true).
    pub visible: bool,
    /// Whether completed thinking blocks in the transcript are expanded.
    pub expanded_history: bool,
}

impl ThinkingState {
    pub fn new(level: ThinkingLevel, visible: bool) -> Self {
        Self { level, visible, expanded_history: true }
    }

    pub fn toggle_visibility(&mut self) -> bool {
        self.visible = !self.visible;
        self.visible
    }

    pub fn toggle_history(&mut self) -> bool {
        self.expanded_history = !self.expanded_history;
        self.expanded_history
    }

    pub fn cycle_level(&mut self) -> ThinkingLevel {
        self.level = match self.level {
            ThinkingLevel::Low => ThinkingLevel::Medium,
            ThinkingLevel::Medium => ThinkingLevel::High,
            ThinkingLevel::High => ThinkingLevel::Low,
        };
        self.level
    }

    #[allow(dead_code)]
    pub fn max_tokens(&self) -> u32 {
        self.level.max_tokens()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cycles_and_toggles() {
        let mut t = ThinkingState::new(ThinkingLevel::Low, true);
        assert_eq!(t.cycle_level(), ThinkingLevel::Medium);
        assert_eq!(t.cycle_level(), ThinkingLevel::High);
        assert_eq!(t.cycle_level(), ThinkingLevel::Low);
        assert!(!t.toggle_visibility());
        assert!(t.toggle_visibility());
    }
}
