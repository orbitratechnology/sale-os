//! Who is signed in, which business is looked at, and asking the cloud.
//!
//! The token is held in memory only: a page that is reloaded or closed is signed out, and nothing
//! on the computer remembers it.

use crate::notices::Notices;
use crate::{clock, ui};
use nsh_core::platform::Os;
use nsh_core::prelude::*;
use nsh_core::url_scheme::HistoryBehavior;
use pos_cloud_client::{self as cloud, Business, Call, Refusal, Status};
use pos_domain::Secret;
use serde::de::DeserializeOwned;
use std::rc::Rc;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Sales,
    Products,
    Registers,
    Account,
}

impl Page {
    pub const ALL: [Self; 4] = [Self::Sales, Self::Products, Self::Registers, Self::Account];

    pub fn name(self) -> String {
        match self {
            Self::Sales => t!("common.sales"),
            Self::Products => t!("common.products"),
            Self::Registers => t!("reports.registers"),
            Self::Account => t!("office.account"),
        }
    }

    /// Its address on the web, so that it can be linked to and the browser's back works.
    fn path(self) -> &'static str {
        match self {
            Self::Sales => "/",
            Self::Products => "/products",
            Self::Registers => "/registers",
            Self::Account => "/account",
        }
    }

    fn at(url: &str) -> Self {
        let path = url.split_once("://").map_or(url, |(_, rest)| rest);
        let path = path.find('/').map_or("/", |at| &path[at..]);
        let path = path.split(['?', '#']).next().unwrap_or_default();
        Self::ALL
            .into_iter()
            .find(|p| p.path() == path)
            .unwrap_or(Self::Sales)
    }
}

/// Why something asked of the cloud was not done.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trouble {
    /// No answer at all.
    Unreachable,
    Refused(Refusal),
}

impl Trouble {
    pub fn says(&self) -> String {
        match self {
            Self::Unreachable => t!("office.unreachable"),
            Self::Refused(why) => match why {
                Refusal::Credentials => t!("shell.that_email_or_password_is_not"),
                Refusal::EmailTaken => t!("office.email_taken"),
                Refusal::SignedOut => t!("shell.you_are_signed_out_sign_in"),
                Refusal::TooMany(_) => t!("shell.too_many_sign_in_attempts_wait"),
                Refusal::Invalid(_) => t!("shell.that_value_is_not_valid_check"),
                Refusal::NotFound => t!("office.not_there"),
                Refusal::Other(_) => t!("office.failed"),
            },
        }
    }
}

/// What a page shows once the cloud has said it.
pub type Loaded<T> = Resource<Rc<T>, Trouble>;

#[derive(Clone, Copy)]
pub struct Office {
    token: Stored<Option<Secret<String>>>,
    email: Signal<String>,
    signed_in: Signal<bool>,
    expired: Signal<bool>,
    /// Goes up with every sign-in, and pages read again what they missed.
    round: Signal<u32>,
    businesses: Signal<Vec<Business>>,
    chosen: Signal<Option<Uuid>>,
    page: Signal<Page>,
    pub notices: Notices,
}

pub fn office() -> Office {
    use_context::<Office>().expect("inside the back office")
}

/// Where the API is: where the page came from. Elsewhere, a cloud on this computer.
async fn origin() -> String {
    let page = if os() == Os::Web { app_url().await } else { None };
    page.and_then(|url| {
        let (scheme, rest) = url.split_once("://")?;
        let host = rest.split(['/', '?', '#']).next()?;
        Some(format!("{scheme}://{host}"))
    })
    .unwrap_or_else(|| "http://127.0.0.1:8080".to_owned())
}

impl Office {
    pub fn new() -> Self {
        Self {
            token: stored(None),
            email: signal(String::new()),
            signed_in: signal(false),
            expired: signal(false),
            round: signal(0),
            businesses: signal(Vec::new()),
            chosen: signal(None),
            page: signal(Page::Sales),
            notices: Notices::new(),
        }
    }

    /// Opens the page the address names, and goes with the browser's back and forward.
    pub fn follow_the_address(self) {
        if os() != Os::Web {
            return;
        }
        spawn(async move {
            if let Some(url) = app_url().await {
                self.page.set(Page::at(&url));
            }
            loop {
                let moved = next_app_url_change().await;
                self.page.set(Page::at(&moved.url));
            }
        });
    }

    pub fn page(self) -> Page {
        self.page.get()
    }

    pub fn go(self, page: Page) {
        if self.page.get_untracked() == page {
            return;
        }
        self.page.set(page);
        if os() == Os::Web
            && let Err(e) = set_app_url_with(page.path(), HistoryBehavior::Push)
        {
            log::warn!("the address stays as it was: {e}");
        }
    }

    /// Read by what reads the cloud itself, to do so again after signing in again.
    pub fn round(self) -> u32 {
        self.round.get()
    }

    pub fn signed_in(self) -> bool {
        self.signed_in.get()
    }

    /// The token ran out while something was on screen.
    pub fn expired(self) -> bool {
        self.expired.get()
    }

    pub fn email(self) -> String {
        self.email.get()
    }

    /// Sends `call` and reads its answer.
    pub async fn ask<T: DeserializeOwned>(self, call: Call<T>) -> Result<T, Trouble> {
        let mut request = HttpRequest::new(call.method, format!("{}{}", origin().await, call.path));
        if let Some(token) = self.token.with(|t| t.clone()) {
            request = request.header("authorization", format!("Bearer {}", token.expose()));
        }
        if let Some(body) = &call.body {
            request = request
                .header("content-type", "application/json")
                .body(body.expose().as_bytes().to_vec());
        }
        let reply = fetch(request).await.map_err(|e| {
            log::warn!("the cloud did not answer: {e}");
            Trouble::Unreachable
        })?;
        call.read(
            reply.status(),
            reply.header("retry-after"),
            reply.text().as_bytes(),
        )
        .map_err(|why| {
            if why == Refusal::SignedOut && self.signed_in.get_untracked() {
                self.expired.set(true);
            }
            Trouble::Refused(why)
        })
    }

    /// Reads what `call` asks for `source`, and again when that changes. `None` reads nothing.
    pub fn load<S: 'static, T: DeserializeOwned + 'static>(
        self,
        source: impl Fn() -> Option<S> + 'static,
        call: impl Fn(S) -> Call<T> + 'static,
    ) -> Loaded<T> {
        resource(
            move || {
                self.round.get();
                source()
            },
            move |s, _| {
                let call = call(s);
                async move { self.ask(call).await.map(Rc::new) }
            },
        )
    }

    pub async fn sign_in(self, email: &str, password: &Secret<String>) -> Result<(), Trouble> {
        let answer = self.ask(cloud::sign_in(email, password)).await?;
        self.token.with(|t| *t = Some(answer.user_access_token));
        let businesses = self.ask(cloud::businesses()).await?;
        batch(|| {
            self.email.set(email.to_owned());
            self.took(businesses);
            self.expired.set(false);
            self.signed_in.set(true);
            self.round.update(|n| *n += 1);
        });
        Ok(())
    }

    pub fn sign_out(self) {
        self.token.with(|t| *t = None);
        batch(|| {
            self.signed_in.set(false);
            self.expired.set(false);
            self.email.set(String::new());
            self.businesses.set(Vec::new());
            self.chosen.set(None);
        });
        self.go(Page::Sales);
    }

    /// Reads the businesses again, after one was changed.
    pub async fn refresh(self) {
        match self.ask(cloud::businesses()).await {
            Ok(all) => batch(|| self.took(all)),
            Err(e) => self.notices.problem(e.says()),
        }
    }

    fn took(self, all: Vec<Business>) {
        let still = self
            .chosen
            .get_untracked()
            .filter(|id| all.iter().any(|b| b.business_id == *id));
        let first = || {
            all.iter()
                .find(|b| b.status == Status::Active)
                .or(all.first())
                .map(|b| b.business_id)
        };
        let next = still.or_else(first);
        self.businesses.set(all);
        self.choose(next);
    }

    /// Days and times are this business's from now on.
    fn choose(self, id: Option<Uuid>) {
        let zone = self.businesses.with_untracked(|all| {
            all.iter()
                .find(|b| Some(b.business_id) == id)
                .map(|b| b.timezone.clone())
        });
        clock::keep_to(&zone.unwrap_or_default());
        self.chosen.set(id);
    }

    /// The one looked at.
    pub fn business(self) -> Option<Business> {
        let id = self.chosen.get();
        self.businesses
            .with(|all| all.iter().find(|b| Some(b.business_id) == id).cloned())
    }

    /// Its id, unless it is not in use: the cloud says nothing of such a business.
    pub fn open(self) -> Option<Uuid> {
        self.business()
            .filter(|b| b.status == Status::Active)
            .map(|b| b.business_id)
    }

    pub fn only_one(self) -> bool {
        self.businesses.with(|all| all.len() < 2)
    }

    /// Chooses among several businesses; nothing with only one.
    pub fn picker(self) -> impl IntoElement {
        when(
            move || !self.only_one(),
            move || {
                ui::choice(
                    || t!("common.business"),
                    move || {
                        self.businesses.with(|all| {
                            all.iter()
                                .map(|b| (b.business_id.to_string(), b.name.clone()))
                                .collect()
                        })
                    },
                    move || self.chosen.get().map(|id| id.to_string()).unwrap_or_default(),
                    move |id| {
                        if let Ok(id) = id.parse() {
                            batch(|| self.choose(Some(id)));
                        }
                    },
                )
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_names_its_page() {
        assert_eq!(Page::at("https://shop.example.com/products?x=1"), Page::Products);
        assert_eq!(Page::at("https://shop.example.com"), Page::Sales);
        assert_eq!(Page::at("https://shop.example.com/nothing"), Page::Sales);
        for page in Page::ALL {
            assert_eq!(Page::at(&format!("http://localhost:8080{}", page.path())), page);
        }
    }
}
