//! Scripted transport input without opening or changing a real terminal.

impl super::Controls {
    pub(in crate::commands::play) fn from_actions_for_test(
        actions: std::sync::mpsc::Receiver<super::Action>,
    ) -> Self {
        Self {
            actions,
            _terminal_mode: Default::default(),
        }
    }
}
