//! Adyen's daily payment accounting report.
//!
//! Source: docs.adyen.com, "Payment accounting report" and "Automatically get
//! reports", read 2026-12-22. Refunds and disputes reach us only by webhook, so
//! this report is the one way to find a webhook that was lost.
//!
//! A line becomes the same update that its webhook would have been: the ids are
//! the same, so a report after the webhook changes nothing.

use std::collections::HashMap;

use crate::gateway::update;
use crate::record::{Basis, Charge, ChargeState, Facts, Lookup};
use crate::{
    Dispute, DisputeState, Mode, Money, PaymentError, Provider, Refund, RefundState, Update,
};

const P: Provider = Provider::Adyen;
const NAME_START: &str = "payments_accounting_report";

/// Whether this is the name of a report that [`updates`] understands. The name
/// becomes part of an address, so it has no other characters.
pub(crate) fn is_report_name(name: &str) -> bool {
    name.len() <= 200
        && name.starts_with(NAME_START)
        && name.ends_with(".csv")
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
}

/// Reads a report. Lines about other merchant accounts and about steps that
/// change nothing for us are left out. One unreadable line refuses the whole
/// file, so that a difference is never overlooked.
pub(crate) fn updates(
    file: &[u8],
    merchant_account: &str,
    mode: Mode,
) -> Result<Vec<Update>, PaymentError> {
    let text = std::str::from_utf8(file).map_err(|_| unexpected("a report that is not text"))?;
    let mut lines = records(text.trim_start_matches('\u{feff}'))?.into_iter();
    let columns: HashMap<String, usize> = lines
        .next()
        .ok_or(unexpected("an empty report"))?
        .into_iter()
        .enumerate()
        .map(|(position, name)| (name.trim().to_owned(), position))
        .collect();
    let column =
        |name: &str, missing: &'static str| columns.get(name).copied().ok_or(unexpected(missing));
    let account = column("Merchant Account", "a report without Merchant Account")?;
    let payment = column("Psp Reference", "a report without Psp Reference")?;
    let reference = column("Merchant Reference", "a report without Merchant Reference")?;
    let kind = column("Record Type", "a report without Record Type")?;
    let currency = column("Main Currency", "a report without Main Currency")?;
    let amount = column("Main Amount", "a report without Main Amount")?;
    // Not a standard column. Without it a refund here cannot be told from the
    // one that its webhook reported.
    let modification = column(
        "Modification Psp Reference",
        "a report without the additional column Modification Psp Reference",
    )?;
    let own_reference = columns.get("Modification Merchant Reference").copied();

    let mut found = Vec::new();
    for line in lines {
        let field = |position: usize| line.get(position).map_or("", |field| field.trim());
        if field(account) != merchant_account {
            continue;
        }
        let Some(change) = Change::of(field(kind)) else {
            continue;
        };
        let amount =
            Money::from_wire_decimal(P, field(amount).trim_start_matches('-'), field(currency))?;
        let payment_id = id(field(payment))?;
        let mut facts = Facts::default();
        let subject = match change {
            Change::Payment(state) => {
                facts
                    .charges
                    .insert(payment_id.clone(), Charge { amount, state });
                payment_id.clone()
            }
            Change::Refund(state) => {
                let refund_id = id(field(modification))?;
                let reference = own_reference
                    .and_then(|position| field(position).split_once('.'))
                    .and_then(|(_, refund)| refund.parse().ok());
                let refund = Refund {
                    amount,
                    state,
                    reference,
                };
                facts.refunds.insert(refund_id.clone(), refund);
                refund_id
            }
            Change::Dispute(state, stage) => {
                let dispute_id = id(field(modification))?;
                let dispute = Dispute {
                    amount,
                    state,
                    stage,
                };
                facts.disputes.insert(dispute_id.clone(), dispute);
                dispute_id
            }
        };
        let lookup = Lookup {
            order: field(reference).parse().ok(),
            checkout_id: None,
            payment_id: Some(payment_id),
        };
        let mut line = update(P, mode, lookup, Basis::Event, facts);
        line.event_key = Some(format!("report:{}:{subject}", field(kind)));
        found.push(line);
    }
    Ok(found)
}

enum Change {
    Payment(ChargeState),
    Refund(RefundState),
    Dispute(DisputeState, u8),
}

impl Change {
    /// The stages are those of the webhooks in `adyen.rs`.
    fn of(record_type: &str) -> Option<Self> {
        Some(match record_type {
            "Authorised" => Self::Payment(ChargeState::Confirmed),
            "Cancelled" | "CaptureFailed" | "Expired" => Self::Payment(ChargeState::Voided),
            "Refunded"
            | "RefundedBulk"
            | "RefundedExternally"
            | "RefundedExternallyWithInfo"
            | "RefundNotProcessed" => Self::Refund(RefundState::Succeeded),
            "RefundFailed" | "RefundedReversed" => Self::Refund(RefundState::Failed),
            "Chargeback" | "ChargebackExternally" | "ChargebackExternallyWithInfo" => {
                Self::Dispute(DisputeState::Open, 2)
            }
            "ChargebackReversed" | "ChargebackReversedExternallyWithInfo" => {
                Self::Dispute(DisputeState::Won, 4)
            }
            "SecondChargeback" => Self::Dispute(DisputeState::Lost, 6),
            _ => return None,
        })
    }
}

fn unexpected(what: &'static str) -> PaymentError {
    PaymentError::UnexpectedResponse { provider: P, what }
}

fn id(value: &str) -> Result<String, PaymentError> {
    crate::http::id(value)
        .map(str::to_owned)
        .map_err(|_| unexpected("a report line without a usable reference"))
}

/// Splits comma-separated text with quoted fields (RFC 4180).
fn records(text: &str) -> Result<Vec<Vec<String>>, PaymentError> {
    let mut records = Vec::new();
    let mut record = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            '"' if quoted && characters.peek() == Some(&'"') => {
                characters.next();
                field.push('"');
            }
            '"' if quoted => quoted = false,
            '"' if field.is_empty() => quoted = true,
            _ if quoted => field.push(character),
            ',' => record.push(std::mem::take(&mut field)),
            '\r' => {}
            '\n' => {
                record.push(std::mem::take(&mut field));
                if record.len() > 1 {
                    records.push(std::mem::take(&mut record));
                }
                record.clear();
            }
            _ => field.push(character),
        }
    }
    if quoted {
        return Err(unexpected("a report that breaks off"));
    }
    record.push(field);
    if record.len() > 1 {
        records.push(record);
    }
    Ok(records)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoted_fields_and_line_ends() {
        assert_eq!(
            records("a,\"b,\"\"c\"\"\nd\",e\r\n\r\n1,,3").unwrap(),
            [vec!["a", "b,\"c\"\nd", "e"], vec!["1", "", "3"]]
        );
        assert!(records("a,\"b").is_err());
    }

    #[test]
    fn only_harmless_names_become_an_address() {
        assert!(is_report_name("payments_accounting_report_2026_12_21.csv"));
        for name in [
            "settlement_detail_report_batch_12.csv",
            "payments_accounting_report_/../x.csv",
            "payments_accounting_report_2026_12_21.xls",
            "payments_accounting_report_%2e.csv",
        ] {
            assert!(!is_report_name(name), "{name}");
        }
    }

    #[test]
    fn a_report_without_the_needed_columns_is_refused() {
        let error = updates(
            b"Merchant Account,Psp Reference\nShop,P1\n",
            "Shop",
            Mode::Test,
        );
        assert!(error.is_err());
    }
}
