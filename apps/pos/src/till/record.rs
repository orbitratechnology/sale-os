//! Sales, returns, stock documents and an item's history, opened from any list that mentions
//! them.

use super::sales::sale;
use super::state::Till;
use super::{audit, returns, stock};
use crate::ui;
use nsh_core::prelude::*;
use pos_domain::{InventoryDocumentId, ReturnId, SaleId, VariantId};
use pos_runtime::dto::AuditRowDto;
use std::rc::Rc;

#[derive(Debug, Clone, PartialEq)]
pub enum Record {
    Sale(SaleId),
    Return(ReturnId),
    Document(InventoryDocumentId),
    /// The stock movements of an item, by its name.
    History(VariantId, String),
    /// An entry of the audit log itself.
    Entry(Rc<AuditRowDto>),
}

impl Record {
    /// What a history row or an audit entry points at, if it is one of these.
    pub fn of(kind: &str, id: &str) -> Option<Self> {
        match kind {
            "sale" => id.parse().ok().map(Self::Sale),
            "return" => id.parse().ok().map(Self::Return),
            "inventory_document" => id.parse().ok().map(Self::Document),
            _ => None,
        }
    }
}

/// What is open beside a list: a record, and the ones it was reached through.
#[derive(Clone, Copy)]
pub struct Trail {
    open: Signal<Vec<Record>>,
    /// Counts what was changed from a record, for the list beside it to read again.
    changes: Signal<u32>,
}

impl Trail {
    pub fn new() -> Self {
        Self {
            open: signal(Vec::new()),
            changes: signal(0),
        }
    }

    /// Something in the list is not as it was.
    pub fn changed(self) {
        self.changes.update(|n| *n += 1);
    }

    pub fn changes(self) -> u32 {
        self.changes.get()
    }

    /// From the list itself.
    pub fn show(self, record: Record) {
        self.open.set(vec![record]);
    }

    /// From the record that is open.
    pub fn follow(self, record: Record) {
        self.open.update(|t| t.push(record));
    }

    pub fn back(self) -> bool {
        let any = self.any();
        self.open.update(|t| {
            t.pop();
        });
        any
    }

    pub fn close(self) {
        self.open.set(Vec::new());
    }

    pub fn any(self) -> bool {
        self.open.with(|t| !t.is_empty())
    }

    /// The step back that a record reached through another one has.
    pub fn way_back(self) -> Option<Box<dyn Fn()>> {
        (self.open.with_untracked(Vec::len) > 1).then(|| {
            Box::new(move || {
                self.back();
            }) as Box<dyn Fn()>
        })
    }

    /// `list`, with what is opened from it. Escape goes back along the trail first.
    pub fn beside(self, store: Till, list: impl IntoElement) -> View {
        store.on_back(move || self.back());
        ui::split(
            list,
            move || self.any(),
            move || {
                let record = self.open.with(|t| t.last().cloned())?;
                Some(untracked(|| match record {
                    Record::Sale(id) => sale::pane(store, self, id),
                    Record::Return(id) => returns::pane(self, id),
                    Record::Document(id) => stock::document::pane(store, self, id),
                    Record::History(id, name) => stock::history::pane(store, self, id, name),
                    Record::Entry(entry) => audit::pane(self, &entry, store.workspace().currency_exponent),
                }))
            },
        )
    }
}
