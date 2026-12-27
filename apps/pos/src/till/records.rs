//! Reads the pages of a list as a table asks for them, and again when what is asked changes.

use super::errors::describe;
use super::state::Till;
use crate::ui::{Need, Rows};
use nsh_core::prelude::*;
use pos_runtime::{ApiError, AppServices};
use std::future::Future;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

/// The runtime gives at most this many rows of a list at once.
const PAGE: usize = 200;
/// Rows kept above the first one in view, so turning back shows them at once.
const ABOVE: usize = 60;

/// Rows of a list, and the way to read them again.
pub struct Reader<T: 'static> {
    pub rows: Rows<T>,
    again: Signal<u32>,
}

impl<T> Clone for Reader<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Reader<T> {}

impl<T> Reader<T> {
    /// Something changed: reads the list again.
    pub fn again(self) {
        self.again.update(|n| *n = n.wrapping_add(1));
    }
}

/// Only the newest question's answer counts.
#[derive(Clone, Copy)]
struct Turn(Stored<u64>);

impl Turn {
    fn next(self) -> u64 {
        self.0.with(|n| {
            *n += 1;
            *n
        })
    }

    fn is(self, turn: u64) -> bool {
        self.0.with(|n| *n == turn)
    }
}

/// A list the runtime counts and gives from any row on. `query` says what is asked; when it
/// changes, the list starts over.
pub fn counted<T, Q, F>(
    till: Till,
    query: impl Fn() -> Q + 'static,
    ask: impl Fn(Arc<AppServices>, Q, u32, u32) -> F + 'static,
) -> Reader<T>
where
    T: Clone + PartialEq + Send + 'static,
    Q: Clone + 'static,
    F: Future<Output = Result<(Vec<T>, u32), ApiError>> + Send + 'static,
{
    let (rows, again) = (Rows::new(), signal(0));
    let turn = Turn(stored(0));
    let (query, ask) = (Rc::new(query), Rc::new(ask));
    let read = {
        let query = query.clone();
        move |start: usize| {
            let (q, ask, mine) = (untracked(|| query()), ask.clone(), turn.next());
            rows.asking();
            spawn(async move {
                let offset = u32::try_from(start).unwrap_or(u32::MAX);
                let answer = till
                    .ask(move |s| ask(s, q, offset, u32::try_from(PAGE).unwrap_or(200)))
                    .await;
                if !turn.is(mine) {
                    return;
                }
                match answer {
                    Ok((found, total)) => rows.window(start, found, total as usize),
                    Err(e) => rows.failed(describe(&e)),
                }
            });
        }
    };
    let first = read.clone();
    effect(move || {
        again.get();
        query();
        untracked(|| first(0));
    });
    rows.on_need(move |need| {
        if let Need::Around(row) = need {
            read(row.saturating_sub(ABOVE));
        }
    });
    Reader { rows, again }
}

/// A list read from its start, each page naming the next.
pub fn paged<T, Q, F>(
    till: Till,
    query: impl Fn() -> Q + 'static,
    ask: impl Fn(Arc<AppServices>, Q, Option<String>) -> F + 'static,
) -> Reader<T>
where
    T: Clone + PartialEq + Send + 'static,
    Q: Clone + 'static,
    F: Future<Output = Result<(Vec<T>, Option<String>), ApiError>> + Send + 'static,
{
    let (rows, again) = (Rows::new(), signal(0));
    let turn = Turn(stored(0));
    let next = stored(None::<String>);
    let (query, ask) = (Rc::new(query), Rc::new(ask));
    let read = {
        let query = query.clone();
        move |after: Option<String>| {
            let (q, ask, mine) = (untracked(|| query()), ask.clone(), turn.next());
            let first = after.is_none();
            rows.asking();
            spawn(async move {
                let answer = till.ask(move |s| ask(s, q, after)).await;
                if !turn.is(mine) {
                    return;
                }
                match answer {
                    Ok((found, following)) => {
                        let more = following.is_some();
                        next.with(|n| *n = following);
                        rows.page(first, found, more);
                    }
                    Err(e) => rows.failed(describe(&e)),
                }
            });
        }
    };
    let first = read.clone();
    effect(move || {
        again.get();
        query();
        untracked(|| first(None));
    });
    rows.on_need(move |need| {
        if let (Need::More, Some(after)) = (need, next.with(|n| n.clone())) {
            read(Some(after));
        }
    });
    Reader { rows, again }
}

/// `value` once nobody has typed for a moment, so that a search runs per word and not per key.
pub fn settled(value: Signal<String>) -> Signal<String> {
    let calm = signal(value.get_untracked());
    let turn = Turn(stored(0));
    effect(move || {
        let now = value.get();
        let mine = turn.next();
        if now == calm.get_untracked() {
            return;
        }
        set_timeout(Duration::from_millis(150), move || {
            if turn.is(mine) {
                calm.set(now.clone());
            }
        });
    });
    calm
}
