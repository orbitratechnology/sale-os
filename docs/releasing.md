# Releasing Sale OS

One workflow, [`release.yml`](../.github/workflows/release.yml), packages Sale OS for every system
with `nsh package` and writes checksums. It runs for a tag `v*`, from the Actions tab (all systems
or one), and when the file itself changes. The web back office goes out with the cloud
([runbook](runbooks/cloud.md)).

## Making a release

1. Raise `version` in `apps/pos/nsh.json` and in the workspace's `Cargo.toml` (they are the same
   number). The build number is the workflow's run number.
2. If event payloads changed: `cargo xtask schema-release`.
3. Tag it: `git tag v0.2.0 && git push origin v0.2.0`.
4. Take the packages from the run's artefacts:

| Artefact | What is in it |
|---|---|
| `sale-os-windows-…` | `Sale OS-setup.exe` (per user, no administrator), a `.zip` of the same, `pilot-tools/` |
| `sale-os-macos-…` | `Sale OS-macos.zip`: one app for Apple silicon and Intel |
| `sale-os-linux-…` | `.deb`, `.rpm` and `.tar.gz` for x86-64 |
| `sale-os-android-…` | `.apk`; also `.aab` for Google Play once there is a keystore |
| `sale-os-ios-…` | `.ipa` once there is a certificate; an unsigned build until then |
| `sale-os-updates-…` | The signed update manifest and the archives, once updates are set up |

Each holds `SHA256SUMS.txt` and the commit in `BUILD.txt`.

## What has to be set up once

A step whose secret is missing is skipped, so everything builds without them. Set them in the
repository's settings (Secrets and variables → Actions).

| For | Secrets | Where they come from |
|---|---|---|
| Windows signing | `WINDOWS_CERTIFICATE` (the `.pfx`, base64), `WINDOWS_CERTIFICATE_PASSWORD` | A certificate authority. Without it SmartScreen warns |
| macOS signing | `MACOS_CERTIFICATE` (the `.p12`, base64), `MACOS_CERTIFICATE_PASSWORD`, `MACOS_IDENTITY` (`Developer ID Application: …`) | Apple Developer Program |
| macOS notarisation | `APPLE_API_KEY` (the `.p8`'s text), `APPLE_API_KEY_ID`, `APPLE_API_ISSUER_ID` | App Store Connect → Users and Access → Integrations |
| iOS | `IOS_CERTIFICATE`, `IOS_CERTIFICATE_PASSWORD`, `IOS_IDENTITY` (`Apple Distribution: …`), `IOS_PROFILE` (the `.mobileprovision`, base64) | Apple Developer Program |
| Android | `ANDROID_KEYSTORE` (base64), `ANDROID_KEYSTORE_PASSWORD`, `ANDROID_KEY_ALIAS` | `keytool -genkeypair -keystore release.jks -alias upload -keyalg RSA -keysize 2048 -validity 10000`. **Keep it: an installed app only accepts updates signed with the same key** |
| Updates | `UPDATE_KEY`; variable `UPDATE_BASE_URL` | See below |
| The cloud | variable `POS_CLOUD_URL`, such as `https://pos.example.com` | The cloud's address ([runbook](runbooks/cloud.md)). A package remembers the address it was built with; `POS_CLOUD_URL` in the environment wins over it |
| Google Drive and OneDrive | variables `POS_GOOGLE_CLIENT_ID`, `POS_ONEDRIVE_CLIENT_ID`; secret `POS_GOOGLE_CLIENT_SECRET` | Registering Sale OS with both ([steps](drives.md)). Without them a till offers no sign-in to a drive |

Uploading to Google Play and App Store Connect is `nsh publish android` and `nsh publish ios`
([NSH: Publishing](https://nsh.dev/docs/publish)). They need the store records first, so the
workflow does not do it. iOS also asks whether the app uses encryption: it does (SQLCipher, TLS),
and the answer is the owner's to give.

## Updates

A till on Windows, macOS or Linux can update itself. It checks once as it starts, and when someone
presses **Settings → About → Check for updates**; it asks before it installs, and an open sale is
there again after the restart. The feature is built in and off, because a till must only ever
install what this project signed. To turn it on:

1. `nsh keygen update` makes a key pair. Put `update.secret` in the secret `UPDATE_KEY` and
   somewhere safe; it is never committed.
2. Add to `apps/pos/nsh.json`:

   ```json
   "updater": { "url": "https://<your host>/sale-os/latest.json", "publicKey": "<contents of update.pub>" }
   ```

3. Set the variable `UPDATE_BASE_URL` to the folder of that address, tag a release, and upload the
   contents of `sale-os-updates-…` there.

A till that has no `updater` in its package never asks, so the first release with it has to be
installed by hand. The prompt's own words are in English for now (NSH's). Phones update through
their stores.

The cloud can refuse tills that are too old (`POS_MIN_APP_VERSION`, E19-T09); they keep selling and
hold what they have to send.

## Before calling it released

CI proves that every package builds and that the screens' tests pass on Windows, macOS and Linux.
It cannot prove what only a device shows. By hand, on each system:

- install, first start, a sale with a real scanner and printer, the drawer, a restart, uninstall;
- the keychain: the second start opens the encrypted data without asking;
- tray, notifications, closing to the tray, the customer's screen on a second display;
- on a phone and a tablet: ten items in a row with the camera, in good and in low light; a network
  printer, the share sheet, rotation, and coming back after an hour in the background;
- on an Android device with a USB receipt printer on an OTG cable: allow it, print, cut, open the
  drawer; pull the cable out while it prints (the receipt must say it may have printed), plug it in
  again and print; two printers of one model, if the shop has them;
- on an Android device and on an iPhone or iPad with a USB stick: choose a folder on it for the
  second copies, back up, restart the app, back up again, check and restore a backup that is only
  on the stick; pull the stick out and back up (Settings must say the copy failed);
- a screen reader (Narrator, VoiceOver, TalkBack) through sign-in and one sale.
