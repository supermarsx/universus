//! The own sessions and second factor of a staff member, and the protection of
//! the admin site for those who manage it.

use super::{AdminPage, Group};

pub(crate) const PAGES: &[AdminPage] = &[AdminPage {
    path: "/security",
    title: "security.title",
    group: Group::System,
    icon: "lock",
    needs: &[],
    in_tab_bar: true,
    // The script removes what the person's rights do not cover.
    body: r#"<div data-view="security">
  <section class="panel" aria-labelledby="sessions-title"><h2 id="sessions-title">{{security.sessions.title}}</h2><p class="lead">{{security.sessions.text}}</p><div data-sessions></div></section>
  <section class="panel" aria-labelledby="factor-title"><h2 id="factor-title">{{security.factor.title}}</h2><div data-factor></div></section>
  <section class="panel" aria-labelledby="passkeys-title"><h2 id="passkeys-title">{{account.passkey.title}}</h2><p>{{account.passkey.about}}</p><div data-passkeys></div></section>
  <div class="columns" data-manage hidden>
    <section class="panel" aria-labelledby="limits-title"><h2 id="limits-title">{{security.limits.title}}</h2><p class="lead">{{security.limits.text}}</p><div data-limits></div></section>
    <section class="panel" aria-labelledby="site-title"><h2 id="site-title">{{security.address.title}}</h2><p>{{security.address.text}}</p><p class="callout">{{security.address.warning}}</p><button type="button" class="danger" data-rotate>{{security.address.rotate}}</button></section>
  </div>
</div>"#,
}];
