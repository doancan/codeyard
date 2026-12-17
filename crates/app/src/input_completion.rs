use ext_ui::{CodeSuggestion, code_completion::CompletionState as ExtensionCompletion};

pub(super) use ext_ui::code_completion::Completion;

/// The completion list of a code field: an extension view's suggestions.
#[derive(Default)]
pub(super) struct CompletionState {
    extension: ExtensionCompletion,
}

impl CompletionState {
    pub(super) fn items(&self) -> &[CodeSuggestion] {
        self.extension.items()
    }

    pub(super) fn set_items(&mut self, items: &[CodeSuggestion]) {
        self.extension.set_items(items);
    }

    pub(super) fn is_sql_workspace(&self) -> bool {
        self.extension.is_sql_workspace()
    }

    pub(super) fn request(&mut self, explicit: bool) {
        if explicit {
            self.extension.show();
        } else {
            self.extension.refresh();
        }
    }

    pub(super) fn dismiss(&mut self) {
        self.extension.dismiss();
    }

    pub(super) fn move_selection(&mut self, down: bool, len: usize) {
        self.extension.move_selection(down, len);
    }

    pub(super) fn current(&self, text: &str, caret: usize) -> Option<Completion<'_>> {
        self.extension.current(text, caret)
    }
}
