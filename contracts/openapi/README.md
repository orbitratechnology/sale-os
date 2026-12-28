# Cloud REST API contract

`pos-cloud.v1.yaml` is the source of truth for the cloud REST API
(`docs/backlog/07-contracts.md` §3). It uses OpenAPI 3.1, so component schemas are plain
JSON Schema 2020-12.

Checks in CI:

- **Without a database:** `apps/cloud-api/tests/contract.rs`. The document itself: every
  `$ref` leads somewhere, operation ids are unique, path parameters, tags and security schemes are
  declared and used, no component is left over. Then health and version policy against their schemas, problem bodies, every documented GET path served, and the
  `ErrorCode` enum equal to `pos_domain::ErrorCode`.
- **Every route** (E16-T06): `apps/cloud-api/tests/contract_routes.rs`, against PostgreSQL. Real
  requests to every operation; each answer's status, content type and body must be ones the
  operation declares, and a route without a case fails the test. Every response example must
  match its schema.
- **Generated requests:** `apps/cloud-api/tests/contract_fuzz.rs` makes up requests from the
  schemas, allowed ones and broken ones, with an owner's or a register's token. There must be no
  server error, no undeclared answer, and no success for a request that the contract does not allow.
  `CONTRACT_CASES` and `CONTRACT_SEED` ask for more, or others.
- **The register's client:** `crates/pos-sync-http` parses each example it would receive.

Adding a route means adding it here with its responses (problem+json errors included), a
case in `contract_routes.rs`, and an AT-12 case in `apps/cloud-api/tests/isolation.rs`.
