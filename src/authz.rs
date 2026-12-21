//! Who can do what. `allowed` is the only decision point; the rest of the code asks it on every request.
//!
//! No "_" pattern here: an extra role or action does not compile until its rule is written.
use std::collections::BTreeSet;

use crate::i18n::t;

/// With no known role, the weakest: `Viewer`, with no instance.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Role {
    #[default]
    Viewer,
    InstanceAdmin,
    Admin,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    // On an instance
    /// Figures, charts, queue and history.
    View,
    /// Pause, resume, limits, and the queue.
    Control,
    // On the installation
    /// Adding, editing and deleting instances. The address is part of it:
    /// pointing it at one's own server would be enough to receive the stored password.
    ManageInstances,
    ManageUsers,
    /// Shared settings and Oxydeck updates.
    ManageSettings,
}

/// `assigned`: the targeted instance is assigned to the account. No effect on actions that do not target an instance.
pub fn allowed(role: Role, action: Action, assigned: bool) -> bool {
    match (role, action) {
        (Role::Viewer, Action::View) => assigned,
        (Role::Viewer, Action::Control | Action::ManageInstances | Action::ManageUsers | Action::ManageSettings) => {
            false
        }
        (Role::InstanceAdmin, Action::View | Action::Control) => assigned,
        (Role::InstanceAdmin, Action::ManageInstances | Action::ManageUsers | Action::ManageSettings) => false,
        (
            Role::Admin,
            Action::View | Action::Control | Action::ManageInstances | Action::ManageUsers | Action::ManageSettings,
        ) => true,
    }
}

impl Role {
    pub const ALL: [Role; 3] = [Role::Viewer, Role::InstanceAdmin, Role::Admin];

    /// Name stored in the database and sent by forms.
    pub fn code(self) -> &'static str {
        match self {
            Role::Viewer => "viewer",
            Role::InstanceAdmin => "instance_admin",
            Role::Admin => "admin",
        }
    }

    pub fn parse(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|r| r.code() == code)
    }

    pub fn label(self) -> String {
        match self {
            Role::Viewer => t!("Viewer"),
            Role::InstanceAdmin => t!("Instance admin"),
            Role::Admin => t!("Global admin"),
        }
    }
}

/// An account's rights: its role, and the instances assigned to it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Access {
    pub role: Role,
    pub instances: BTreeSet<i64>,
}

impl Access {
    /// All rights: environment account, first account, or no-login mode.
    pub fn admin() -> Self {
        Access { role: Role::Admin, instances: BTreeSet::new() }
    }

    /// Action on an instance.
    pub fn can_on(&self, action: Action, instance: i64) -> bool {
        allowed(self.role, action, self.instances.contains(&instance))
    }

    /// Action on the installation.
    pub fn can(&self, action: Action) -> bool {
        allowed(self.role, action, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decision_table() {
        use Action::*;
        // Action, then (not assigned, assigned) for each role, from weakest to strongest.
        for (action, expected) in [
            (View, [(false, true), (false, true), (true, true)]),
            (Control, [(false, false), (false, true), (true, true)]),
            (ManageInstances, [(false, false), (false, false), (true, true)]),
            (ManageUsers, [(false, false), (false, false), (true, true)]),
            (ManageSettings, [(false, false), (false, false), (true, true)]),
        ] {
            for (role, want) in Role::ALL.into_iter().zip(expected) {
                assert_eq!((allowed(role, action, false), allowed(role, action, true)), want, "{role:?} {action:?}");
            }
        }
    }

    #[test]
    fn nothing_is_allowed_by_default() {
        let nobody = Access::default();
        assert!(!nobody.can_on(Action::View, 1) && !nobody.can(Action::ManageUsers));
        assert_eq!(Role::parse("root"), None);
        assert!(Role::ALL.into_iter().all(|r| Role::parse(r.code()) == Some(r)));
    }
}
