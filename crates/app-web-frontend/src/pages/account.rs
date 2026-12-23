//! Account, security and privacy pages.

use super::{AccessLevel, RouteEntry};

const fn page(path: &'static str, title: &'static str, nav_order: u16) -> RouteEntry {
    RouteEntry {
        path,
        title,
        access: AccessLevel::Authenticated,
        nav_section: Some("account"),
        nav_order,
    }
}

pub(crate) const ROUTES: &[RouteEntry] = &[
    page("/account/settings", "Account Settings", 130),
    page("/account/notifications", "Notification Channels", 135),
    page("/account/appearance", "Appearance", 138),
    page("/account/security", "Security Dashboard", 140),
    page("/account/2fa", "2FA Setup", 150),
    page("/account/password", "Password Change", 155),
    page("/account/email", "Email Verification", 160),
    page("/account/phone", "Phone Number", 165),
    page("/account/assistants", "Assistants", 170),
    page("/account/privacy", "Privacy and Data Management", 180),
];

pub(crate) fn body_for(title: &str) -> Option<String> {
    let view = match title {
        "Account Settings" => "account",
        "Notification Channels" => "channels",
        "Appearance" => "appearance",
        "Security Dashboard" => "security",
        "2FA Setup" => "two-step",
        "Password Change" => "password",
        "Email Verification" => "email",
        "Phone Number" => "phone",
        "Assistants" => "assistants",
        "Privacy and Data Management" => "privacy",
        _ => return None,
    };
    // Filled by `template_page`, which knows the settings.
    let more = if view == "privacy" {
        r#" data-backup-days="@backup-days""#
    } else {
        ""
    };
    Some(format!(
        r#"<div class="account-view" data-view="{view}"{more}><div class="loading-state"><span class="spinner" aria-hidden="true"></span>{{{{account.loading}}}}</div></div>"#
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::CLIENT_JS;

    #[test]
    fn every_account_page_has_a_view_in_the_script() {
        for entry in ROUTES {
            let body = body_for(entry.title).unwrap();
            let view = body.split("data-view=\"").nth(1).unwrap();
            let view = view.split('"').next().unwrap();
            assert!(
                CLIENT_JS.contains(&format!("registerView('{view}'")),
                "{}: {view}",
                entry.path
            );
        }
    }
}
