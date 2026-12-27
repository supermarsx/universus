//! The permissions of staff. The same names are in the `permissions` table; a
//! test in app-admin-api compares the two.

macro_rules! permissions {
    ($($variant:ident => $name:literal,)*) => {
        /// What a staff role can allow. Routes name one of these, so a route
        /// with a misspelt or invented permission does not compile.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum Permission {
            $($variant,)*
        }

        impl Permission {
            pub const ALL: &'static [Self] = &[$(Self::$variant,)*];

            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $name,)*
                }
            }
        }
    };
}

/// Held by superadmin only. Stands for every permission, also later ones.
pub const EVERY_PERMISSION: &str = "*";

permissions! {
    UserRead => "user:read",
    UserPersonal => "user:personal",
    UserWrite => "user:write",
    UserVerifyEmail => "user:verify_email",
    UserBan => "user:ban",
    UserTag => "user:tag",
    UserMute => "user:mute",
    UserWarn => "user:warn",
    UserAssist => "user:assist",
    UserImpersonate => "user:impersonate",
    ContentModerate => "content:moderate",
    TicketsManage => "tickets:manage",
    ReportsRead => "reports:read",
    ReportsWrite => "reports:write",
    AllianceManage => "alliance:manage",
    FleetManage => "fleet:manage",
    GameConfig => "game:config",
    GameConfigRead => "game:config:read",
    GameConfigWrite => "game:config:write",
    GameConfigEconomy => "game:config:economy",
    GameConfigCombat => "game:config:combat",
    GameConfigUniverse => "game:config:universe",
    GameConfigFeatures => "game:config:features",
    GameEvents => "game:events",
    GameResources => "game:resources",
    UniverseManage => "universe:manage",
    UniverseGenerateBots => "universe:generate_bots",
    BotManage => "bot:manage",
    BotConfig => "bot:config",
    ShopManage => "shop:manage",
    ShopConfig => "shop:config",
    ShopAnalytics => "shop:analytics",
    AnalyticsView => "analytics:view",
    AnalyticsExport => "analytics:export",
    ConfigRead => "config:read",
    ConfigWrite => "config:write",
    ConfigTemplates => "config:templates",
    MonitoringRead => "monitoring:read",
    MonitoringWrite => "monitoring:write",
    AuditRead => "audit:read",
    StaffChat => "staff:chat",
    AdminManage => "admin:manage",
    SecurityManage => "security:manage",
    McpUse => "mcp:use",
    McpApprove => "mcp:approve",
    ServerMigrations => "server:migrations",
    SmsRead => "notifications:sms:read",
    SmsWrite => "notifications:sms:write",
    PaymentsRead => "payments:read",
    PaymentsPrices => "payments:prices",
    PaymentsRefund => "payments:refund",
    PaymentsReconcile => "payments:reconcile",
    PaymentsRetention => "payments:retention",
    PrivacyRead => "privacy:read",
    PrivacyManage => "privacy:manage",
    PrivacyRetention => "privacy:retention",
    AdsManage => "ads:manage",
    AdsConsent => "ads:consent",
}

impl Permission {
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|known| known.as_str() == name)
    }

    /// Whether a list of permission names, as stored for an account, includes
    /// this one.
    pub fn granted_by<S: AsRef<str>>(self, held: &[S]) -> bool {
        held.iter()
            .any(|name| [EVERY_PERMISSION, self.as_str()].contains(&name.as_ref()))
    }
}

impl std::fmt::Display for Permission {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_unique_and_only_exact_ones_grant() {
        for permission in Permission::ALL {
            assert_eq!(Permission::parse(permission.as_str()), Some(*permission));
        }
        assert!(Permission::parse(EVERY_PERMISSION).is_none());
        assert!(Permission::UserBan.granted_by(&["user:ban"]));
        assert!(Permission::UserBan.granted_by(&["*"]));
        assert!(!Permission::UserBan.granted_by(&["user:read", "user:*", "user"]));
        assert!(!Permission::GameConfigWrite.granted_by(&["game:config"]));
        assert!(!Permission::UserBan.granted_by::<&str>(&[]));
    }
}
