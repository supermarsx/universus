//! One status model for four gateways.
//!
//! A [`PaymentRecord`] collects facts: which payments were confirmed, which
//! refunds and disputes exist and how they stand. The status is always worked
//! out from the facts, so notices that arrive twice or in the wrong order lead
//! to the same result.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{Currency, Mode, Money, OrderReference, PaymentError, Provider, RefundReference};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaymentStatus {
    /// Known to us only. No checkout exists yet.
    Created,
    /// A checkout exists. Nothing is confirmed. Also used while a confirmed
    /// amount differs from the order; [`PaymentRecord::attention`] says so.
    Pending,
    Paid,
    /// The last attempt failed. The buyer may still try again, so a later
    /// confirmation can turn this into `Paid`.
    Failed,
    Cancelled,
    Expired,
    PartlyRefunded,
    Refunded,
    /// A dispute is open. Its amount is not ours for now.
    Disputed,
    /// A dispute was decided for us. The payment stands.
    ChargebackWon,
    /// A dispute was decided against us. Its amount is gone.
    ChargebackLost,
}

impl PaymentStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Pending => "pending",
            Self::Paid => "paid",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Expired => "expired",
            Self::PartlyRefunded => "partly_refunded",
            Self::Refunded => "refunded",
            Self::Disputed => "disputed",
            Self::ChargebackWon => "chargeback_won",
            Self::ChargebackLost => "chargeback_lost",
        }
    }
}

/// Something a person should look at.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Attention {
    /// Money arrived, but not the amount or currency of the order.
    AmountMismatch,
    /// The order was paid more than once.
    DuplicatePayment,
    /// A confirmed payment was undone before it was settled.
    PaymentVoided,
    /// Refunds and disputes add up to more than was paid.
    OverRefunded,
    /// Money arrived for an order that the buyer or staff had given up.
    PaidAfterCancel,
    /// A second checkout exists for the same order.
    SecondCheckout,
    /// The gateway reported a state this crate does not know. It was not
    /// treated as paid.
    UnknownProviderState(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(crate) enum CheckoutState {
    Open,
    /// The buyer finished; the money is still on its way.
    Processing,
    Expired,
    Cancelled,
    Completed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(crate) enum ChargeState {
    Confirmed,
    Voided,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Charge {
    pub amount: Money,
    pub state: ChargeState,
}

/// Ordered by how final a state is, for notices that arrive in any order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RefundState {
    Pending,
    Succeeded,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Refund {
    pub amount: Money,
    pub state: RefundState,
    /// Our reference, if the refund was started through this crate.
    pub reference: Option<RefundReference>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DisputeState {
    /// A question from the bank. No money has moved.
    Inquiry,
    /// Closed without a decision or loss.
    Closed,
    Won,
    Open,
    Lost,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Dispute {
    pub amount: Money,
    pub state: DisputeState,
    /// Position in the gateway's dispute procedure. A later stage wins over an
    /// earlier one, whatever order the notices arrive in.
    pub(crate) stage: u8,
}

/// What a gateway told us, already in our terms.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct Facts {
    pub checkout: Option<CheckoutState>,
    /// The buyer approved and the money must now be captured (PayPal).
    pub needs_capture: bool,
    /// `None` if the source cannot tell.
    pub attempt_failed: Option<bool>,
    pub cancel_requested: bool,
    /// We ended the order, and the gateway has not confirmed yet that its page
    /// is closed.
    #[serde(default)]
    pub page_may_be_open: bool,
    pub charges: BTreeMap<String, Charge>,
    /// The checkout says it was paid, without naming the payment (Adyen).
    pub completed_amount: Option<Money>,
    pub refunds: BTreeMap<String, Refund>,
    pub disputes: BTreeMap<String, Dispute>,
    pub unknown: BTreeSet<String>,
}

impl Facts {
    /// Keeps an unknown gateway state, reduced to a short harmless label.
    pub fn flag(&mut self, field: &str, value: &str) {
        let value: String = value
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || "_-.".contains(*c))
            .take(64)
            .collect();
        self.unknown.insert(format!("{field}:{value}"));
    }
}

/// The ids by which an update can be matched to an order.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lookup {
    pub order: Option<OrderReference>,
    pub checkout_id: Option<String>,
    pub payment_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Basis {
    /// The gateway's full current state, read at this time (milliseconds).
    Snapshot(i64),
    /// A single signed event.
    Event,
}

/// A verified change to one payment. Only the gateways create these.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Update {
    pub(crate) provider: Provider,
    pub(crate) mode: Mode,
    pub(crate) lookup: Lookup,
    pub(crate) event_key: Option<String>,
    pub(crate) basis: Basis,
    pub(crate) facts: Facts,
}

impl Update {
    pub fn provider(&self) -> Provider {
        self.provider
    }

    pub fn lookup(&self) -> &Lookup {
        &self.lookup
    }

    /// Unique per gateway event, or `None` where the gateway has no event ids.
    pub fn event_key(&self) -> Option<&str> {
        self.event_key.as_deref()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The record changed. Compare the two states and act on the difference.
    Changed {
        before: PaymentStatus,
        after: PaymentStatus,
    },
    /// The update brought nothing new.
    Unchanged,
    /// This event was applied before. The replay was refused.
    Replayed,
    /// Newer state is already recorded.
    Stale,
}

/// An update that does not belong to the record it was applied to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WrongPayment;

impl std::fmt::Display for WrongPayment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the update belongs to another payment")
    }
}

impl std::error::Error for WrongPayment {}

/// Everything known about the payment of one order. Store it as JSON next to
/// the order and change it only inside a transaction that locks the row.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaymentRecord {
    provider: Provider,
    mode: Mode,
    order: OrderReference,
    expected: Money,
    checkout_id: Option<String>,
    snapshot_at: i64,
    facts: Facts,
    seen: BTreeSet<String>,
}

impl PaymentRecord {
    /// `expected` is the server's own price. Everything a gateway reports is
    /// compared with it.
    pub fn new(provider: Provider, mode: Mode, order: OrderReference, expected: Money) -> Self {
        Self {
            provider,
            mode,
            order,
            expected,
            checkout_id: None,
            snapshot_at: i64::MIN,
            facts: Facts::default(),
            seen: BTreeSet::new(),
        }
    }

    pub fn provider(&self) -> Provider {
        self.provider
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn order(&self) -> &OrderReference {
        &self.order
    }

    pub fn expected(&self) -> Money {
        self.expected
    }

    pub fn checkout_id(&self) -> Option<&str> {
        self.checkout_id.as_deref()
    }

    /// The gateway's id of the confirmed payment. Index it: some notices name
    /// only this id.
    pub fn payment_id(&self) -> Option<&str> {
        self.confirmed()
            .max_by_key(|(_, charge)| charge.amount == self.expected)
            .map(|(id, _)| id.as_str())
    }

    pub fn refunds(&self) -> &BTreeMap<String, Refund> {
        &self.facts.refunds
    }

    pub fn disputes(&self) -> &BTreeMap<String, Dispute> {
        &self.facts.disputes
    }

    /// Whether this event was applied before.
    pub fn has_seen(&self, event_key: &str) -> bool {
        self.seen.contains(event_key)
    }

    /// Store the checkout before the buyer is redirected. If the order ended
    /// meanwhile, do not redirect: it stays ended, and its page has to be
    /// closed with [`PaymentGateway::cancel_checkout`].
    ///
    /// [`PaymentGateway::cancel_checkout`]: crate::PaymentGateway::cancel_checkout
    pub fn attach_checkout(&mut self, checkout_id: &str) {
        self.checkout_id = Some(checkout_id.to_owned());
        if self.has_ended() {
            self.facts.page_may_be_open = true;
        }
        self.facts.checkout.get_or_insert(CheckoutState::Open);
    }

    /// For a checkout that the gateway has forgotten. PayPal drops unapproved
    /// orders and then answers [`PaymentError::NotFound`].
    pub fn mark_expired(&mut self) {
        self.facts.needs_capture = false;
        self.facts.page_may_be_open = false;
        self.facts.checkout = self.facts.checkout.max(Some(CheckoutState::Expired));
    }

    /// Gives up an order whose checkout has no id yet. `page_may_exist` if the
    /// gateway was asked for one.
    pub fn mark_cancelled(&mut self, page_may_exist: bool) {
        self.facts.needs_capture = false;
        self.facts.cancel_requested = true;
        self.facts.page_may_be_open = page_may_exist;
        self.facts.checkout = self.facts.checkout.max(Some(CheckoutState::Cancelled));
    }

    /// Cancelled or expired without a payment. This is never undone, except by
    /// money that arrives all the same.
    pub fn has_ended(&self) -> bool {
        matches!(
            self.facts.checkout,
            Some(CheckoutState::Expired | CheckoutState::Cancelled)
        )
    }

    /// Whether the buyer may still have a page where the order can be paid, or
    /// the money may be on its way.
    pub fn can_still_be_paid(&self) -> bool {
        if self.confirmed().next().is_some() {
            return false;
        }
        match self.facts.checkout {
            None | Some(CheckoutState::Open) => true,
            Some(CheckoutState::Processing) => !self.has_failed_for_good(&self.facts),
            Some(CheckoutState::Expired | CheckoutState::Cancelled) => self.facts.page_may_be_open,
            Some(CheckoutState::Completed) => false,
        }
    }

    /// A finished checkout whose payment failed. Only an Adyen link takes
    /// another attempt; elsewhere that needs a new checkout.
    fn has_failed_for_good(&self, facts: &Facts) -> bool {
        self.provider != Provider::Adyen
            && facts.checkout == Some(CheckoutState::Processing)
            && facts.attempt_failed == Some(true)
    }

    /// The buyer approved, and [`PaymentGateway::capture`] must collect the
    /// money.
    ///
    /// [`PaymentGateway::capture`]: crate::PaymentGateway::capture
    pub fn needs_capture(&self) -> bool {
        self.facts.needs_capture
            && !self.facts.cancel_requested
            && self.confirmed_minor().is_none()
            && !matches!(self.facts.checkout, Some(CheckoutState::Expired))
    }

    pub(crate) fn cancel_requested(&self) -> bool {
        self.facts.cancel_requested
    }

    fn confirmed(&self) -> impl Iterator<Item = (&String, &Charge)> {
        self.facts
            .charges
            .iter()
            .filter(|(_, charge)| charge.state == ChargeState::Confirmed)
    }

    /// The amount in the order's currency. A different currency counts as the
    /// whole order, so that nothing is ever credited too generously.
    fn in_order_currency(&self, amount: Money) -> i64 {
        if amount.currency() == self.expected.currency() {
            amount.minor()
        } else {
            self.expected.minor()
        }
    }

    /// What was confirmed, provided that one payment matches the order exactly.
    fn confirmed_minor(&self) -> Option<i64> {
        if self.facts.charges.is_empty() {
            return self
                .facts
                .completed_amount
                .filter(|amount| *amount == self.expected)
                .map(|amount| amount.minor());
        }
        self.confirmed()
            .any(|(_, charge)| charge.amount == self.expected)
            .then(|| {
                self.confirmed()
                    .filter(|(_, charge)| charge.amount.currency() == self.expected.currency())
                    .map(|(_, charge)| charge.amount.minor())
                    .sum()
            })
    }

    fn refunded_minor(&self, include_pending: bool) -> i64 {
        self.facts
            .refunds
            .values()
            .filter(|refund| {
                refund.state == RefundState::Succeeded
                    || (include_pending && refund.state == RefundState::Pending)
            })
            .map(|refund| self.in_order_currency(refund.amount))
            .sum()
    }

    fn disputed_minor(&self) -> i64 {
        self.facts
            .disputes
            .values()
            .filter(|dispute| matches!(dispute.state, DisputeState::Open | DisputeState::Lost))
            .map(|dispute| self.in_order_currency(dispute.amount))
            .sum()
    }

    /// The part of the order that is paid and still ours: nothing before
    /// confirmation, less after a refund or while a dispute is open or lost.
    /// Credit in proportion to this, and correct the credit when it changes.
    pub fn retained(&self) -> Money {
        let left = self.confirmed_minor().unwrap_or(0)
            - self.refunded_minor(false)
            - self.disputed_minor();
        Money::clamped(left.min(self.expected.minor()), self.expected.currency())
    }

    /// The most that can still be refunded. Pending refunds count as spent.
    pub fn refundable(&self) -> Money {
        let left = self
            .confirmed()
            .filter(|(_, charge)| charge.amount.currency() == self.expected.currency())
            .map(|(_, charge)| charge.amount.minor())
            .sum::<i64>()
            - self.refunded_minor(true)
            - self.disputed_minor();
        Money::clamped(left, self.expected.currency())
    }

    pub fn currency(&self) -> Currency {
        self.expected.currency()
    }

    pub fn status(&self) -> PaymentStatus {
        let facts = &self.facts;
        let has_dispute = |state| facts.disputes.values().any(|d| d.state == state);
        let refunded = self.refunded_minor(false);
        if self.confirmed().next().is_some() || self.confirmed_minor().is_some() {
            if has_dispute(DisputeState::Open) {
                return PaymentStatus::Disputed;
            }
            if has_dispute(DisputeState::Lost) {
                return PaymentStatus::ChargebackLost;
            }
            let Some(confirmed) = self.confirmed_minor() else {
                let received: i64 = self
                    .confirmed()
                    .map(|(_, charge)| self.in_order_currency(charge.amount))
                    .sum();
                return if refunded > 0 && refunded >= received {
                    PaymentStatus::Refunded
                } else {
                    PaymentStatus::Pending
                };
            };
            return if refunded >= confirmed {
                PaymentStatus::Refunded
            } else if confirmed - refunded < self.expected.minor() {
                PaymentStatus::PartlyRefunded
            } else if has_dispute(DisputeState::Won) {
                PaymentStatus::ChargebackWon
            } else {
                PaymentStatus::Paid
            };
        }
        let voided = !facts.charges.is_empty();
        match facts.checkout {
            _ if voided => PaymentStatus::Failed,
            Some(CheckoutState::Cancelled) => PaymentStatus::Cancelled,
            Some(CheckoutState::Expired) if facts.cancel_requested => PaymentStatus::Cancelled,
            Some(CheckoutState::Expired) => PaymentStatus::Expired,
            _ if facts.attempt_failed == Some(true) => PaymentStatus::Failed,
            None if self.checkout_id.is_none() => PaymentStatus::Created,
            _ => PaymentStatus::Pending,
        }
    }

    pub fn attention(&self) -> Vec<Attention> {
        let mut found: Vec<Attention> = Vec::new();
        let confirmed = self.confirmed().count();
        let received = confirmed > 0
            || (self.facts.charges.is_empty() && self.facts.completed_amount.is_some());
        if received && self.confirmed_minor().is_none() {
            found.push(Attention::AmountMismatch);
        }
        if confirmed > 1 {
            found.push(Attention::DuplicatePayment);
        }
        if received && self.facts.cancel_requested {
            found.push(Attention::PaidAfterCancel);
        }
        if self
            .facts
            .charges
            .values()
            .any(|charge| charge.state == ChargeState::Voided)
        {
            found.push(Attention::PaymentVoided);
        }
        if let Some(total) = self.confirmed_minor() {
            if self.refunded_minor(false) + self.disputed_minor() > total {
                found.push(Attention::OverRefunded);
            }
        }
        for label in &self.facts.unknown {
            found.push(if label == SECOND_CHECKOUT {
                Attention::SecondCheckout
            } else {
                Attention::UnknownProviderState(label.clone())
            });
        }
        found
    }

    /// Applies a verified update. Applying the same update again, or several
    /// updates in another order, ends in the same state.
    pub fn apply(&mut self, update: &Update) -> Result<Outcome, WrongPayment> {
        let known_payment = update
            .lookup
            .payment_id
            .as_ref()
            .is_some_and(|id| self.facts.charges.contains_key(id));
        let known_checkout =
            self.checkout_id.is_some() && self.checkout_id == update.lookup.checkout_id;
        let same_order = match &update.lookup.order {
            Some(order) => *order == self.order,
            None => known_payment || known_checkout,
        };
        if update.provider != self.provider || update.mode != self.mode || !same_order {
            return Err(WrongPayment);
        }
        if let Some(key) = &update.event_key {
            if self.seen.contains(key) {
                return Ok(Outcome::Replayed);
            }
        }
        let other_checkout =
            update.lookup.checkout_id.is_some() && self.checkout_id.is_some() && !known_checkout;
        if let Basis::Snapshot(at) = update.basis {
            if !other_checkout {
                if at < self.snapshot_at {
                    return Ok(Outcome::Stale);
                }
                self.snapshot_at = at;
            }
        }

        let before = (self.status(), self.fingerprint());
        if self.checkout_id.is_none() {
            self.checkout_id = update.lookup.checkout_id.clone();
        }
        self.merge(
            &update.facts,
            matches!(update.basis, Basis::Snapshot(_)),
            other_checkout,
        );
        if let Some(key) = &update.event_key {
            self.seen.insert(key.clone());
        }
        Ok(if before.1 == self.fingerprint() {
            Outcome::Unchanged
        } else {
            Outcome::Changed {
                before: before.0,
                after: self.status(),
            }
        })
    }

    fn fingerprint(&self) -> String {
        serde_json::to_string(&(&self.facts, &self.checkout_id)).unwrap_or_default()
    }

    fn merge(&mut self, new: &Facts, snapshot: bool, other_checkout: bool) {
        let has_ended = self.has_ended();
        let is_closed =
            new.checkout >= Some(CheckoutState::Expired) || self.has_failed_for_good(new);
        let old = &mut self.facts;
        if is_closed && !other_checkout {
            old.page_may_be_open = false;
        }
        if other_checkout {
            old.unknown.insert(SECOND_CHECKOUT.to_owned());
        } else if snapshot && new.checkout.is_some() {
            // An order that ended stays ended, whatever its page says (PayPal
            // cannot cancel one), unless money did arrive.
            old.checkout = if has_ended {
                old.checkout.max(new.checkout)
            } else {
                new.checkout
            };
            old.needs_capture = new.needs_capture;
            old.attempt_failed = new.attempt_failed.or(old.attempt_failed);
        } else {
            old.checkout = old.checkout.max(new.checkout);
            old.needs_capture |= new.needs_capture;
            old.attempt_failed = old.attempt_failed.max(new.attempt_failed);
        }
        old.cancel_requested |= new.cancel_requested;
        if let Some(amount) = new.completed_amount {
            old.completed_amount = Some(amount);
        }
        old.unknown.extend(new.unknown.iter().cloned());

        for (id, charge) in &new.charges {
            match old.charges.get_mut(id) {
                Some(known) if snapshot => *known = charge.clone(),
                Some(known) => known.state = known.state.max(charge.state),
                None => {
                    old.charges.insert(id.clone(), charge.clone());
                }
            }
        }
        for (id, refund) in &new.refunds {
            match old.refunds.get_mut(id) {
                Some(known) => {
                    if snapshot || refund.state > known.state {
                        known.state = refund.state;
                        known.amount = refund.amount;
                    }
                    if known.reference.is_none() {
                        known.reference = refund.reference.clone();
                    }
                }
                None => {
                    old.refunds.insert(id.clone(), refund.clone());
                }
            }
        }
        for (id, dispute) in &new.disputes {
            match old.disputes.get_mut(id) {
                Some(known) => {
                    if snapshot || (dispute.stage, dispute.state) > (known.stage, known.state) {
                        *known = dispute.clone();
                    }
                }
                None => {
                    old.disputes.insert(id.clone(), dispute.clone());
                }
            }
        }
    }

    /// Checks a refund against the record and returns the payment to refund.
    pub(crate) fn check_refund(&self, amount: Money) -> Result<&str, PaymentError> {
        if self.confirmed().next().is_none() {
            return Err(if self.confirmed_minor().is_some() {
                PaymentError::PaymentReferenceUnknown
            } else {
                PaymentError::NotAllowedNow("nothing was paid")
            });
        }
        if amount.currency() != self.expected.currency() {
            return Err(PaymentError::InvalidRequest(
                "the refund must use the payment's currency",
            ));
        }
        if amount.minor() > self.refundable().minor() {
            return Err(PaymentError::RefundExceedsPayment);
        }
        self.payment_id()
            .ok_or(PaymentError::PaymentReferenceUnknown)
    }
}

const SECOND_CHECKOUT: &str = "second_checkout";

#[cfg(test)]
mod tests {
    use super::*;

    const EVENT: Basis = Basis::Event;

    fn eur(minor: i64) -> Money {
        Money::new(minor, "EUR".parse().unwrap()).unwrap()
    }

    fn record() -> PaymentRecord {
        let order = "order-1".parse().unwrap();
        let mut record = PaymentRecord::new(Provider::Adyen, Mode::Test, order, eur(999));
        record.attach_checkout("PL1");
        record
    }

    fn update(key: &str, basis: Basis, change: impl FnOnce(&mut Facts)) -> Update {
        let mut facts = Facts::default();
        change(&mut facts);
        Update {
            provider: Provider::Adyen,
            mode: Mode::Test,
            lookup: Lookup {
                order: Some("order-1".parse().unwrap()),
                ..Lookup::default()
            },
            event_key: (!key.is_empty()).then(|| key.to_owned()),
            basis,
            facts,
        }
    }

    fn paid(id: &str, amount: Money) -> Update {
        update(&format!("paid-{id}"), EVENT, |facts| {
            facts.charges.insert(
                id.into(),
                Charge {
                    amount,
                    state: ChargeState::Confirmed,
                },
            );
        })
    }

    fn refund(state: RefundState, minor: i64) -> Update {
        update(&format!("refund-{state:?}"), EVENT, |facts| {
            facts.refunds.insert(
                "R1".into(),
                Refund {
                    amount: eur(minor),
                    state,
                    reference: None,
                },
            );
        })
    }

    fn dispute(state: DisputeState, stage: u8) -> Update {
        update(&format!("dispute-{stage}"), EVENT, |facts| {
            facts.disputes.insert(
                "D1".into(),
                Dispute {
                    amount: eur(999),
                    state,
                    stage,
                },
            );
        })
    }

    #[test]
    fn every_order_of_the_same_notices_ends_in_the_same_state() {
        let failed_try = update("try", EVENT, |facts| facts.attempt_failed = Some(true));
        let updates = [
            failed_try,
            paid("P1", eur(999)),
            refund(RefundState::Pending, 400),
            refund(RefundState::Succeeded, 400),
            dispute(DisputeState::Open, 2),
            dispute(DisputeState::Won, 3),
        ];
        let mut order: Vec<usize> = (0..updates.len()).collect();
        let mut seen = 0;
        permute(&mut order, 0, &mut |order| {
            let mut record = record();
            for index in order {
                record.apply(&updates[*index]).unwrap();
            }
            assert_eq!(record.status(), PaymentStatus::PartlyRefunded, "{order:?}");
            assert_eq!(record.retained(), eur(599));
            seen += 1;
        });
        assert_eq!(seen, 720);
    }

    fn permute(items: &mut Vec<usize>, at: usize, visit: &mut dyn FnMut(&[usize])) {
        if at == items.len() {
            return visit(items);
        }
        for other in at..items.len() {
            items.swap(at, other);
            permute(items, at + 1, visit);
            items.swap(at, other);
        }
    }

    #[test]
    fn an_ended_order_never_opens_again() {
        let snapshot = |at, state| {
            update("", Basis::Snapshot(at), |facts| {
                facts.checkout = Some(state)
            })
        };
        for end in [
            |record: &mut PaymentRecord| record.mark_cancelled(true),
            |record: &mut PaymentRecord| record.mark_expired(),
        ] {
            let order = "order-1".parse().unwrap();
            let mut record = PaymentRecord::new(Provider::Adyen, Mode::Test, order, eur(999));
            assert!(record.can_still_be_paid());
            end(&mut record);
            let ended = record.status();
            // The answer with the page comes after the end.
            record.attach_checkout("PL1");
            assert!(record.can_still_be_paid(), "the page has to be closed");
            for (at, state) in [(1, CheckoutState::Open), (2, CheckoutState::Processing)] {
                record.apply(&snapshot(at, state)).unwrap();
                assert_eq!(record.status(), ended);
                assert!(record.can_still_be_paid());
            }
            record.apply(&snapshot(3, CheckoutState::Expired)).unwrap();
            assert_eq!(record.status(), ended);
            assert!(!record.can_still_be_paid());
            // Money that was faster is not lost, and staff hear of it.
            record.apply(&paid("P1", eur(999))).unwrap();
            assert_eq!(record.status(), PaymentStatus::Paid);
            assert_eq!(
                record.attention() == [Attention::PaidAfterCancel],
                ended == PaymentStatus::Cancelled
            );
        }
    }

    #[test]
    fn a_record_stored_before_is_read() {
        let mut stored = serde_json::to_value(record()).unwrap();
        let facts = stored["facts"].as_object_mut().unwrap();
        assert!(facts.remove("page_may_be_open").is_some());
        let read: PaymentRecord = serde_json::from_value(stored).unwrap();
        assert_eq!(read.status(), PaymentStatus::Pending);
    }

    #[test]
    fn a_replayed_event_is_refused() {
        let mut record = record();
        let event = paid("P1", eur(999));
        assert!(matches!(
            record.apply(&event),
            Ok(Outcome::Changed {
                before: PaymentStatus::Pending,
                after: PaymentStatus::Paid
            })
        ));
        for _ in 0..9 {
            assert_eq!(record.apply(&event), Ok(Outcome::Replayed));
        }
        // The record survives storage with its memory of events.
        let json = serde_json::to_string(&record).unwrap();
        let mut stored: PaymentRecord = serde_json::from_str(&json).unwrap();
        assert_eq!(stored.apply(&event), Ok(Outcome::Replayed));
    }

    #[test]
    fn a_wrong_amount_or_currency_is_never_paid() {
        for amount in [
            eur(998),
            eur(1000),
            Money::new(999, "USD".parse().unwrap()).unwrap(),
        ] {
            let mut record = record();
            record.apply(&paid("P1", amount)).unwrap();
            assert_eq!(record.status(), PaymentStatus::Pending);
            assert_eq!(record.retained().minor(), 0);
            assert_eq!(record.attention(), vec![Attention::AmountMismatch]);
        }
    }

    #[test]
    fn an_unknown_state_is_kept_and_flagged_but_not_paid() {
        let mut record = record();
        let odd = update("odd", EVENT, |facts| facts.flag("status", "su<b>per_paid"));
        record.apply(&odd).unwrap();
        assert_eq!(record.status(), PaymentStatus::Pending);
        assert_eq!(
            record.attention(),
            vec![Attention::UnknownProviderState("status:subper_paid".into())]
        );
    }

    #[test]
    fn a_refund_that_fails_later_gives_the_money_back() {
        let mut record = record();
        record.apply(&paid("P1", eur(999))).unwrap();
        record.apply(&refund(RefundState::Succeeded, 999)).unwrap();
        assert_eq!(record.status(), PaymentStatus::Refunded);
        record.apply(&refund(RefundState::Failed, 999)).unwrap();
        assert_eq!(record.status(), PaymentStatus::Paid);
        assert_eq!(record.retained(), eur(999));
    }

    #[test]
    fn a_dispute_takes_the_money_until_it_is_won() {
        let mut record = record();
        record.apply(&paid("P1", eur(999))).unwrap();
        record.apply(&dispute(DisputeState::Open, 2)).unwrap();
        assert_eq!(record.status(), PaymentStatus::Disputed);
        assert_eq!(record.retained().minor(), 0);
        record.apply(&dispute(DisputeState::Won, 3)).unwrap();
        assert_eq!(record.status(), PaymentStatus::ChargebackWon);
        assert_eq!(record.retained(), eur(999));
        record.apply(&dispute(DisputeState::Lost, 4)).unwrap();
        assert_eq!(record.status(), PaymentStatus::ChargebackLost);
        assert_eq!(record.retained().minor(), 0);
    }

    #[test]
    fn a_second_payment_is_flagged_and_refundable() {
        let mut record = record();
        record.apply(&paid("P1", eur(999))).unwrap();
        record.apply(&paid("P2", eur(999))).unwrap();
        assert_eq!(record.status(), PaymentStatus::Paid);
        assert_eq!(record.retained(), eur(999));
        assert_eq!(record.refundable(), eur(1998));
        assert_eq!(record.attention(), vec![Attention::DuplicatePayment]);
        record.apply(&refund(RefundState::Succeeded, 999)).unwrap();
        assert_eq!(record.status(), PaymentStatus::Paid);
    }

    #[test]
    fn an_older_snapshot_does_not_undo_a_newer_one() {
        let mut record = record();
        let at = |time, state| {
            update("", Basis::Snapshot(time), |facts| {
                facts.checkout = Some(state);
            })
        };
        record.apply(&at(20, CheckoutState::Expired)).unwrap();
        assert_eq!(
            record.apply(&at(10, CheckoutState::Open)),
            Ok(Outcome::Stale)
        );
        assert_eq!(record.status(), PaymentStatus::Expired);
    }

    #[test]
    fn an_update_for_another_payment_is_refused() {
        let mut other_order = paid("P1", eur(999));
        other_order.lookup.order = Some("order-2".parse().unwrap());
        let mut other_mode = paid("P1", eur(999));
        other_mode.mode = Mode::Live;
        let mut nameless = paid("P1", eur(999));
        nameless.lookup.order = None;
        for update in [other_order, other_mode, nameless] {
            assert_eq!(record().apply(&update), Err(WrongPayment));
        }
    }

    #[test]
    fn refunds_are_checked_against_what_is_left() {
        let mut record = record();
        assert!(matches!(
            record.check_refund(eur(1)),
            Err(PaymentError::NotAllowedNow(_))
        ));
        record.apply(&paid("P1", eur(999))).unwrap();
        record.apply(&refund(RefundState::Pending, 500)).unwrap();
        assert_eq!(record.check_refund(eur(499)), Ok("P1"));
        assert_eq!(
            record.check_refund(eur(500)),
            Err(PaymentError::RefundExceedsPayment)
        );
        let dollars = Money::new(1, "USD".parse().unwrap()).unwrap();
        assert!(record.check_refund(dollars).is_err());
    }
}
