//! The permission catalogue. Custom roles pick from it and cannot invent entries.

/// A permission name such as `connection.view`. Only the constants below exist.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Permission(&'static str);

impl Permission {
    pub fn as_str(&self) -> &'static str {
        self.0
    }

    /// Looks a permission up by name; unknown names yield `None`.
    pub fn parse(name: &str) -> Option<Permission> {
        CATALOGUE.iter().copied().find(|p| p.0 == name)
    }
}

macro_rules! catalogue {
    ($($ident:ident = $name:literal),* $(,)?) => {
        $(pub const $ident: Permission = Permission($name);)*
        /// Every permission, in declaration order.
        pub const CATALOGUE: &[Permission] = &[$($ident),*];
    };
}

catalogue! {
    ORGANIZATION_VIEW = "organization.view",
    ORGANIZATION_MANAGE = "organization.manage",
    WORKSPACE_CREATE = "workspace.create",
    WORKSPACE_DELETE = "workspace.delete",
    PROJECT_CREATE = "project.create",
    PROJECT_MANAGE = "project.manage",
    CONNECTION_VIEW = "connection.view",
    CONNECTION_CREATE = "connection.create",
    CONNECTION_UPDATE = "connection.update",
    CONNECTION_DELETE = "connection.delete",
    CONNECTION_TEST = "connection.test",
    SECRET_VIEW_METADATA = "secret.view_metadata",
    SECRET_MANAGE = "secret.manage",
    INTEGRATION_DESIGN = "integration.design",
    INTEGRATION_TEST = "integration.test",
    INTEGRATION_PUBLISH = "integration.publish",
    WORKFLOW_VIEW = "workflow.view",
    WORKFLOW_EXECUTE = "workflow.execute",
    WORKFLOW_APPROVE = "workflow.approve",
    DEPLOYMENT_CREATE = "deployment.create",
    DEPLOYMENT_PROMOTE = "deployment.promote",
    DEPLOYMENT_ROLLBACK = "deployment.rollback",
    DEVICE_VIEW = "device.view",
    DEVICE_MANAGE = "device.manage",
    DEVICE_COMMAND_READ = "device.command.read",
    DEVICE_COMMAND_WRITE = "device.command.write",
    API_PUBLISH = "api.publish",
    API_CONSUMER_MANAGE = "api.consumer.manage",
    NOTIFICATION_VIEW = "notification.view",
    NOTIFICATION_MANAGE = "notification.manage",
    NOTIFICATION_TEST = "notification.test",
    RUNTIME_VIEW = "runtime.view",
    RUNTIME_MANAGE = "runtime.manage",
    AUDIT_VIEW = "audit.view",
    SECURITY_POLICY_MANAGE = "security.policy.manage",
}

/// Permissions no default role holds. They need an explicit grant plus approval.
pub const NEVER_BY_DEFAULT: &[Permission] = &[DEVICE_COMMAND_WRITE];

/// Permissions that always need a recorded approval, even for a holder of the grant.
pub const REQUIRES_APPROVAL: &[Permission] = &[DEVICE_COMMAND_WRITE];

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn names_are_unique_and_dotted_lowercase() {
        let mut seen = HashSet::new();
        for p in CATALOGUE {
            assert!(seen.insert(p.as_str()), "duplicate {}", p.as_str());
            assert!(p.as_str().contains('.'));
            assert!(
                p.as_str()
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c == '.' || c == '_')
            );
        }
    }

    #[test]
    fn parse_finds_known_and_rejects_unknown_names() {
        assert_eq!(Permission::parse("connection.view"), Some(CONNECTION_VIEW));
        assert_eq!(Permission::parse("connection.everything"), None);
        assert_eq!(Permission::parse(""), None);
    }

    #[test]
    fn approval_and_never_by_default_lists_only_hold_catalogue_entries() {
        for p in NEVER_BY_DEFAULT.iter().chain(REQUIRES_APPROVAL) {
            assert!(CATALOGUE.contains(p));
        }
    }
}
