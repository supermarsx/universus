//! The forms between a visitor and the admin site. `client/steps.js` sends
//! them. They name `post`, so that a browser without scripts never puts a
//! password into an address, and their buttons are off until the script listens,
//! so that Enter before that loses nothing.

pub(crate) const SIGN_IN: &str = r#"<form class="auth-form" method="post" data-step-form="sign-in" novalidate>
  <div data-step="password">
    <p class="lead">{{admin.sign_in.text}}</p>
    <div class="field"><label for="email">{{admin.field.email}}</label><input id="email" name="email" type="email" autocomplete="username" required aria-describedby="email-error"><p class="field-error" id="email-error" hidden></p></div>
    <div class="field"><label for="password">{{admin.field.password}}</label><input id="password" name="password" type="password" autocomplete="current-password" required aria-describedby="password-error"><p class="field-error" id="password-error" hidden></p></div>
    <button type="button" class="secondary wide" data-mail-send>{{public.login.mail_send}}</button>
  </div>
  <div data-step="mail" hidden>
    <p class="lead">{{public.login.mail_sent}}</p>
    <div class="field"><label for="mailCode">{{public.login.mail_code}}</label><input id="mailCode" name="mailCode" autocomplete="one-time-code" autocapitalize="none" spellcheck="false" required disabled aria-describedby="mailCode-hint mailCode-error"><p class="field-hint" id="mailCode-hint">{{admin.sign_in.mail_hint}}</p><p class="field-error" id="mailCode-error" hidden></p></div>
  </div>
  <div data-step="code" hidden>
    <div class="field"><label for="code">{{admin.field.code}}</label><input id="code" name="code" autocomplete="one-time-code" autocapitalize="none" spellcheck="false" required disabled aria-describedby="code-hint code-error"><p class="field-hint" id="code-hint">{{admin.field.code_hint}}</p><p class="field-error" id="code-error" hidden></p></div>
    <button type="button" class="secondary wide" data-passkey hidden>{{public.passkey.use}}</button>
  </div>
  <button type="button" class="secondary wide" data-start-over hidden>{{public.login.back}}</button>
  <button type="submit" class="wide" disabled data-held>{{admin.sign_in.submit}}</button>
  <p class="form-feedback" role="status"></p>
</form>"#;

pub(crate) const ENROL: &str = r#"<form class="auth-form" method="post" data-step-form="enrol" novalidate>
  <p class="lead">{{admin.enrol.text}}</p>
  <div class="field"><label for="password">{{admin.field.password}}</label><input id="password" name="password" type="password" autocomplete="current-password" required aria-describedby="password-error"><p class="field-error" id="password-error" hidden></p></div>
  <button type="submit" class="wide" disabled data-held>{{admin.enrol.submit}}</button>
  <p class="form-feedback" role="status"></p>
</form>
<form class="auth-form" method="post" data-step-form="enrol-code" novalidate hidden>
  <p>{{admin.enrol.add}}</p>
  <div class="qr" data-qr hidden></div>
  <p class="secret-key"><code data-secret></code> <button type="button" class="secondary compact-button" data-copy>{{admin.copy}}</button></p>
  <p><a data-secret-link>{{admin.enrol.open_app}}</a></p>
  <div class="field"><label for="code">{{admin.enrol.code}}</label><input id="code" name="code" inputmode="numeric" autocomplete="one-time-code" pattern="[0-9 ]{6,7}" required aria-describedby="code-error"><p class="field-error" id="code-error" hidden></p></div>
  <button type="submit" class="wide" disabled data-held>{{admin.enrol.confirm}}</button>
  <p class="form-feedback" role="status"></p>
</form>
<section class="auth-form" data-recovery hidden tabindex="-1" aria-labelledby="recovery-title">
  <h2 id="recovery-title">{{admin.recovery.title}}</h2>
  <p>{{admin.recovery.text}}</p>
  <ul class="recovery-codes" data-codes></ul>
  <button type="button" class="wide" data-continue>{{admin.recovery.continue}}</button>
</section>"#;

pub(crate) const APPROVE: &str = r#"<form class="auth-form" method="post" data-step-form="approve" novalidate>
  <p class="lead">{{admin.approve.text}}</p>
  <div class="field"><label for="activation">{{admin.approve.code}}</label><input id="activation" name="activation" autocomplete="off" autocapitalize="none" spellcheck="false" required aria-describedby="activation-hint activation-error"><p class="field-hint" id="activation-hint">{{admin.approve.hint}}</p><p class="field-error" id="activation-error" hidden></p></div>
  <button type="submit" class="wide" disabled data-held>{{admin.approve.submit}}</button>
  <p class="form-feedback" role="status"></p>
</form>"#;

pub(crate) const CONFIRM_TEXT: &str = r#"<p class="lead">{{admin.confirm.text}}</p>"#;

pub(crate) const LOCKED_TEXT: &str = r#"<p class="lead">{{admin.locked.text}}</p>"#;

/// After either of the two texts above, and in the dialog of a step-up.
pub(crate) const CONFIRM: &str = r#"<form class="auth-form" method="post" data-step-form="confirm" novalidate>
  <div class="field"><label for="password">{{admin.field.password}}</label><input id="password" name="password" type="password" autocomplete="current-password" required aria-describedby="password-error"><p class="field-error" id="password-error" hidden></p></div>
  <div class="field"><label for="code">{{admin.field.code}}</label><input id="code" name="code" autocomplete="one-time-code" autocapitalize="none" spellcheck="false" required aria-describedby="code-hint code-error"><p class="field-hint" id="code-hint">{{admin.field.code_hint}}</p><p class="field-error" id="code-error" hidden></p></div>
  <button type="button" class="secondary wide" data-passkey hidden>{{public.passkey.use}}</button>
  <button type="submit" class="wide" disabled data-held>{{admin.confirm.submit}}</button>
  <p class="form-feedback" role="status"></p>
</form>"#;

pub(crate) const RESUME: &str = r#"<form class="auth-form" method="post" data-step-form="resume">
  <button type="submit" class="wide" disabled data-held>{{admin.confirm.submit}}</button>
  <p class="form-feedback" role="status"></p>
</form>"#;

pub(crate) const UNAVAILABLE: &str = r#"<p>{{admin.unavailable.text}}</p><div class="dialog-actions"><button type="button" data-reload>{{shell.view.retry}}</button></div>"#;
