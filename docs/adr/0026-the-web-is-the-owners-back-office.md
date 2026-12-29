# ADR-026: The web version is the owner's back office

- **Status:** Accepted; confirmed by the owner on 2026-12-28
- **Date:** 2026-12-27
- **Source:** Owner's request (ADR-025), "ignore features which a platform doesn't support"

## Context

A browser has no encrypted SQLite of ours, no serial or raw network printing, no USB scanner in
the background and no keychain. A till there would be a second product with weaker promises, and
the promise is that a completed sale is on this computer's disk. What owners lacked was a way to
see the business away from the shop: the cloud had the API and no screens.

## Decision

- The web build of `apps/pos` (`src/office`) is a back office over the cloud API: sign up and in,
  sales by day and register, products (to read), registers (see and disconnect), account
  and business deletion.
- It shares the till's components, words and tokens, and calls the cloud through
  `pos-cloud-client`, which knows the contract and no transport.
- It is served from the API's own origin (Workers static assets, ADR-028; `POS_WEB_DIR` on a
  developer's computer), with a content policy that allows the
  site's own files and API and nothing else. There is no CORS.
- The session is the short access token, in memory. A reload or 15 minutes asks for the password
  again; nothing that opens the business is kept in the browser.

## Consequences

- Prices and staff are changed at a till, where permissions, approval and audit already are.
- Staying signed in needs refresh tokens for owners in an HttpOnly cookie: a change to the API,
  worth making if owners ask for it.
