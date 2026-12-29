//! Another name for now: typed on your own row in the channel tree, it lasts until you leave that
//! server. What is saved for it stays, and is what you go by the next time you connect.

use crate::{App, Task, onboarding, ui};

/// The name being typed on your own row.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PassingName {
    pub name: String,
    /// Why it can't be used, once that was tried.
    pub problem: Option<&'static str>,
}

impl App {
    /// Opens the field on your own row, with the name you go by there now.
    pub(super) fn open_passing_name(&mut self) -> Task {
        if !self.live() {
            return Task::none();
        }
        let Some(name) = (self.own_id()).and_then(|id| Some(self.find_member(id)?.name.clone()))
        else {
            return Task::none();
        };
        let server = self.server_mut();
        // The first click of the two picked you.
        server.selected_members.clear();
        server.passing_name = Some(PassingName {
            name,
            problem: None,
        });
        Task::Focus(ui::Field::PassingName)
    }

    pub(super) fn type_passing_name(&mut self, typed: &str) {
        if let Some(draft) = &mut self.server_mut().passing_name {
            draft.name = (typed.chars())
                .filter(|c| !c.is_control())
                .take(*onboarding::NICKNAME_LENGTH.end())
                .collect();
            draft.problem = None;
        }
    }

    /// Goes by what was typed. Nothing typed is the saved name again. One that can't be used
    /// says why and waits for another, unless you have `left` the field.
    pub(super) fn submit_passing_name(&mut self, left: bool) -> Task {
        let Some(draft) = self.server_mut().passing_name.take() else {
            return Task::none();
        };
        let typed = draft.name.trim();
        let name = if typed.is_empty() {
            self.name_for(self.server()).to_owned()
        } else {
            typed.to_owned()
        };
        if let Some(problem) = onboarding::nickname_problem(&name) {
            if left {
                return Task::none();
            }
            self.server_mut().passing_name = Some(PassingName {
                problem: Some(problem),
                ..draft
            });
            return Task::Focus(ui::Field::PassingName);
        }
        let now = self.own_id().and_then(|id| self.find_member(id));
        if now.is_none_or(|me| me.name != name)
            && let Some(id) = self.active
        {
            self.rename_on(id, &name);
        }
        Task::none()
    }
}
