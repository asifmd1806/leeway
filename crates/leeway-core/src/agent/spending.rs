//! What a session spends: the spend book, charging each model call, the report, and stopping at the session's limit.

use super::*;

impl Agent {
    /// Keep to the limits `book` holds (see [`crate::spend`]).
    pub fn set_spend_book(&mut self, book: crate::spend::SpendBook) {
        self.spend = Some(book);
    }

    pub fn spend_book(&self) -> Option<&crate::spend::SpendBook> {
        self.spend.as_ref()
    }

    /// Where the session stands against the spend limits (all off without a spend book).
    pub fn spend_report(&self) -> crate::spend::SpendReport {
        let meter = self.family_meter();
        match &self.spend {
            Some(book) => book.report(&meter),
            None => crate::spend::report(&crate::spend::Limits::default(), &meter),
        }
    }

    /// What counts against the session's spend limit: its own meter, with its threads' spending added; for a thread,
    /// the session that started it and all of its threads (one limit covers them all).
    pub fn family_meter(&self) -> Meter {
        family_meter(&self.session.dir, &self.meta)
    }

    /// Why no more model calls may be made, if a limit is reached: the spend book's limits, or the config's
    /// `max_cost_usd`.
    pub fn spend_stop(&self) -> Option<String> {
        if self.spend.is_some() {
            if let Some(m) = self.spend_report().stop_message() {
                return Some(m);
            }
        }
        let max = self.config.max_cost_usd?;
        (self.family_meter().cost_usd >= max).then(|| format!("max_cost_usd={max} reached"))
    }

    /// Count one model call on the meter, and send an [`Event::Spend`] for displays.
    pub(super) fn charge(&mut self, what: &str, usage: &crate::provider::Usage, pricing: Option<&Pricing>) {
        let model = self.config.model.clone();
        self.charge_on(what, &model, usage, pricing);
    }

    /// [`Agent::charge`] for a call that ran on `model` rather than the session's own.
    pub(super) fn charge_on(
        &mut self,
        what: &str,
        model: &str,
        usage: &crate::provider::Usage,
        pricing: Option<&Pricing>,
    ) {
        self.meta.meter.charge_on(what, model, usage, pricing);
        self.publish_spend();
    }

    pub(super) fn publish_spend(&mut self) {
        if self.spend.is_some() && self.observer.is_some() {
            let report = self.spend_report();
            self.observe(Event::Spend { report });
        }
    }
}
