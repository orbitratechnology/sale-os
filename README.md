# Sale OS

A point of sale for retail shops that keeps selling without the internet. The till runs natively
on Windows, macOS, Linux, Android and iOS; owners look after the business from any browser.
Everything is Rust: the screens are built with [Native Shell (NSH)](https://nsh.dev), the data is
in encrypted SQLite on the till, and a cloud on Cloudflare Workers keeps several tills in step.

- Product requirements: [docs/PRD.md](docs/PRD.md)
- Architecture: [docs/backlog/02-architecture-and-modules.md](docs/backlog/02-architecture-and-modules.md)
  and the [decisions](docs/adr/README.md)
- Look, spacing, icons and motion: [DESIGN.md](DESIGN.md)
- Progress: [docs/backlog/status.md](docs/backlog/status.md)
- Releasing, signing and updates: [docs/releasing.md](docs/releasing.md)
- Running the cloud: [docs/runbooks/cloud.md](docs/runbooks/cloud.md)
- Installing and supporting a shop: [docs/runbooks/pilot-runbook.md](docs/runbooks/pilot-runbook.md)

## What runs where

| | Windows, macOS, Linux | Android, iOS | Web |
|---|---|---|---|
| What it is | A till | A till | The owner's back office |
| Data | Encrypted SQLite, key in the system's keychain | The same, key in the Keystore / Keychain | The cloud's |
| Scanning | Keyboard, serial and USB HID scanners | Bluetooth keyboard scanners, camera | — |
| Receipt printers | Network, serial, USB, system printers | Network; USB on Android | — |
| Also | Tray, menus, customer screen, reports in a window of their own, notifications, scales, pole displays | Notifications, share sheet | — |

## Set up

| Tool | Version | Notes |
|---|---|---|
| Rust | 1.97.0 | `rust-toolchain.toml` pins it; `rustup` installs it by itself |
| Linux | Ubuntu 24.04 or newer | `sudo apt install libgtk-4-dev libdbus-1-dev clang` |
| Windows | 10 (1809) or newer | Visual Studio Build Tools; [Strawberry Perl](https://strawberryperl.com) (OpenSSL is built from source; Git's Perl will not do) |
| macOS | 14 or newer | Xcode Command Line Tools; Xcode for iOS |
| `nsh` | 0.11 | Only to package, and for phones and the web: [installation](https://nsh.dev/docs/installation) |
| Android | SDK 36, NDK 27 or newer | `TARGET_RANLIB` set to the NDK's `llvm-ranlib` (OpenSSL is built from source) |
| Node | 22 | Only to deploy the cloud ([runbook](docs/runbooks/cloud.md)) |

## Every day

```sh
cargo run -p pos-app                 # the till, on this computer
SALE_OS_TOUCH=1 cargo run -p pos-app # with a tablet's sizes
cargo test --workspace               # every test, the screens' too; no window is needed
cargo clippy --workspace --all-targets -- -D warnings

cd apps/pos
nsh run --target android             # on a phone or an emulator
nsh run --target web                 # the back office

cargo xtask check-deps               # which crate may use which (docs/backlog/02 §3)
cargo xtask trace                    # every P0 requirement has a task
cargo xtask acceptance               # AT-01 to AT-13, with a report
cargo xtask window-smoke             # the real window on a virtual screen (Linux)

# Something to sell (close the till first; --yes deletes what is there, backups are kept)
cargo xtask seed --profile demo20 --yes   # a Sri Lankan demo shop; its PINs are printed
cargo xtask seed --profile month --yes    # the same shop with a month of sales behind it
cargo xtask seed --profile bench50k --yes # 50,000 products
cargo xtask db-reset --yes                # nothing: the till opens its setup
```

The cloud, with the back office, on this computer:

```sh
(cd apps/pos && nsh package --target web)
export POS_JWT_SIGNING_KEY=$(head -c 32 /dev/urandom | base64) POS_DATA_DIR=target/cloud
POS_WEB_DIR="apps/pos/.nsh/out/Sale OS" cargo run -p cloud-api --features local  # http://localhost:8787
POS_CLOUD_URL=http://localhost:8787 cargo run -p pos-app         # a till that can link to it
cargo test -p cloud-api -p pos-cloud-db -p sync-e2e
cargo test -p cloud-api --test back_office -- --ignored          # every page in Chromium
```

## Where things are

- `apps/pos`: the app. `src/till` is the till, `src/office` the back office, `src/ui` the
  components both are made of, `locales` the words in English, Sinhala and Tamil
- `apps/cloud-api`: the cloud, tried on ordinary SQLite; `apps/cloud-worker`: the same on Cloudflare
- `crates/pos-domain`: the rules, as pure functions; `crates/pos-application`: what people do with
  them; `crates/pos-local-db`: SQLite
- `crates/pos-runtime`: the till without a screen, which the app calls
- `xtask`: the repository's own commands
