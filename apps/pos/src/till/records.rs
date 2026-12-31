//! Reads the pages of a list as a table asks for them, and again when what is asked changes.

use super::errors::describe;
use super::state::Till;
use crate::ui::{self, Need, Rows, Tone};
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
) -> Rows<T>
where
    T: Clone + PartialEq + Send + 'static,
    Q: Clone + 'static,
    F: Future<Output = Result<(Vec<T>, u32), ApiError>> + Send + 'static,
{
    let rows = Rows::new();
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
        query();
        untracked(|| first(0));
    });
    rows.on_need(move |need| {
        if let Need::Around(row) = need {
            read(row.saturating_sub(ABOVE));
        }
    });
    rows
}

/// A list the runtime gives whole.
pub fn whole<T, Q, F>(
    till: Till,
    query: impl Fn() -> Q + 'static,
    ask: impl Fn(Arc<AppServices>, Q) -> F + 'static,
) -> Rows<T>
where
    T: Clone + PartialEq + Send + 'static,
    Q: Clone + 'static,
    F: Future<Output = Result<Vec<T>, ApiError>> + Send + 'static,
{
    // One page that holds everything: nothing is ever asked for again but by a new question.
    counted(till, query, move |s, q, _, _| {
        let all = ask(s, q);
        async move {
            let rows = all.await?;
            let total = u32::try_from(rows.len()).unwrap_or(u32::MAX);
            Ok((rows, total))
        }
    })
}

/// A list the runtime gives whole, with something about all of it.
pub fn whole_with<T, X, Q, F>(
    till: Till,
    query: impl Fn() -> Q + 'static,
    ask: impl Fn(Arc<AppServices>, Q) -> F + 'static,
) -> (Rows<T>, Signal<Option<X>>)
where
    T: Clone + PartialEq + Send + 'static,
    X: PartialEq + Send + 'static,
    Q: 'static,
    F: Future<Output = Result<(Vec<T>, X), ApiError>> + Send + 'static,
{
    let (rows, about) = (Rows::new(), signal(None));
    let turn = Turn(stored(0));
    let ask = Rc::new(ask);
    effect(move || {
        let (q, ask, mine) = (query(), ask.clone(), turn.next());
        untracked(|| rows.asking());
        spawn(async move {
            let answer = till.ask(move |s| ask(s, q)).await;
            if !turn.is(mine) {
                return;
            }
            match answer {
                Ok((found, all)) => batch(|| {
                    about.set(Some(all));
                    rows.all(found);
                }),
                Err(e) => rows.failed(describe(&e)),
            }
        });
    });
    (rows, about)
}

/// A list read from its start, each page naming the next.
pub fn paged<T, Q, F>(
    till: Till,
    query: impl Fn() -> Q + 'static,
    ask: impl Fn(Arc<AppServices>, Q, Option<String>) -> F + 'static,
) -> Rows<T>
where
    T: Clone + PartialEq + Send + 'static,
    Q: Clone + 'static,
    F: Future<Output = Result<(Vec<T>, Option<String>), ApiError>> + Send + 'static,
{
    let rows = Rows::new();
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
        query();
        untracked(|| first(None));
    });
    rows.on_need(move |need| {
        if let (Need::More, Some(after)) = (need, next.with(|n| n.clone())) {
            read(Some(after));
        }
    });
    rows
}

/// One thing read from the runtime, and the way to read it again.
pub struct Loaded<T: 'static> {
    value: Signal<Option<Rc<T>>>,
    problem: Signal<Option<String>>,
    busy: Signal<bool>,
    again: Signal<u32>,
}

impl<T> Clone for Loaded<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Loaded<T> {}

/// Reads what `query` says, and again when that changes. What was read stays until the next
/// answer, so nothing flickers.
pub fn load<T, Q, F>(
    till: Till,
    query: impl Fn() -> Q + 'static,
    ask: impl Fn(Arc<AppServices>, Q) -> F + 'static,
) -> Loaded<T>
where
    T: PartialEq + Send + 'static,
    Q: 'static,
    F: Future<Output = Result<T, ApiError>> + Send + 'static,
{
    let loaded = Loaded {
        value: signal(None),
        problem: signal(None),
        busy: signal(true),
        again: signal(0),
    };
    let turn = Turn(stored(0));
    let ask = Rc::new(ask);
    effect(move || {
        loaded.again.get();
        let q = query();
        let (ask, mine) = (ask.clone(), turn.next());
        spawn(async move {
            loaded.busy.set(true);
            let answer = till.ask(move |s| ask(s, q)).await;
            if !turn.is(mine) {
                return;
            }
            batch(|| {
                loaded.busy.set(false);
                match answer {
                    Ok(value) => {
                        loaded.value.set(Some(Rc::new(value)));
                        loaded.problem.set(None);
                    }
                    Err(e) => loaded.problem.set(Some(describe(&e))),
                }
            });
        });
    });
    loaded
}

impl<T: PartialEq + 'static> Loaded<T> {
    pub fn get(self) -> Option<Rc<T>> {
        self.value.get()
    }

    pub fn busy(self) -> bool {
        self.busy.get()
    }

    /// Something changed: reads it again.
    pub fn again(self) {
        self.again.update(|n| *n = n.wrapping_add(1));
    }

    /// Reads it again, and forgets what it said before.
    pub fn afresh(self) {
        self.value.set(None);
        self.again();
    }

    /// What it says once it is there; until then that it loads, or why it does not.
    pub fn show<E: IntoElement>(self, show: impl Fn(&T) -> E + 'static) -> View {
        view()
            .flex_grow(1.0)
            .child(dynamic(move || {
                self.problem
                    .get()
                    .map(|p| ui::banner(Tone::Danger, p).into_element())
            }))
            .child(dynamic(move || match self.value.get() {
                Some(value) => Some(untracked(|| show(&value).into_element())),
                None => self
                    .problem
                    .with(Option::is_none)
                    .then(|| ui::loading().into_element()),
            }))
    }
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
