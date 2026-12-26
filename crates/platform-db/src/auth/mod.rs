//! Accounts, sessions and login throttles.

mod accounts;
mod action_tokens;
mod email_login;
mod names;
mod passkeys;
mod second_factors;
mod sessions;
mod throttle;
mod types;
mod verification;

pub use accounts::*;
pub use action_tokens::*;
pub use email_login::email_login_code;
pub use names::*;
pub use passkeys::*;
pub use second_factors::*;
pub use types::*;
pub use verification::*;

pub(crate) use action_tokens::{mark_address_verified, mask_email, queue_notice, BY_HOST, BY_LINK};
pub(crate) use sessions::locked_principal;
pub(crate) use verification::insert_terms_acceptance;

// Nothing public in these yet beyond `Database` methods; types added later are
// exported without another edit here.
#[allow(unused_imports)]
pub use sessions::*;
#[allow(unused_imports)]
pub use throttle::*;
