# Google Drive and OneDrive: registering Sale OS

An owner can sign in to their own Google Drive or OneDrive from a till, and Sale OS puts one encrypted backup a day
there ([ADR-040](adr/0040-the-owners-drive-with-a-code.md)). Google and Microsoft only let an app in that they know. So
whoever publishes Sale OS registers it once with each, for free, and gives the build the ids they hand out. **Until
then the buttons are not shown**, and everything else works.

## Google (about 20 minutes)

1. Open <https://console.cloud.google.com> with the account that Sale OS shall belong to, and make a project named
   `Sale OS`.
2. **APIs & Services → Library:** find *Google Drive API* and press **Enable**.
3. **Google Auth Platform → Branding:** the app's name (`Sale OS`), an address for support, and your address. To show
   the name and a logo to everybody, Google also wants a website and a privacy policy, and checks them (some days).
4. **Audience:** *External*, then press **Publish app**, so that it says *In production*. While it says *Testing*, only
   100 people whom you enter can sign in, **and each sign-in ends after seven days**.
5. **Data access → Add or remove scopes:** only `https://www.googleapis.com/auth/drive.file`. With it Google shows the
   app nothing but the files it made itself, and asks for no review of the app.
6. **Clients → Create client → TVs and Limited Input devices.** Note the *client ID* and the *client secret*. (This
   secret is built into every copy of an app of this kind. Google says itself that it is none.)

## Microsoft (about 10 minutes)

1. Open <https://entra.microsoft.com> → **App registrations → New registration.** Name: `Sale OS`; this is also what the
   folder in people's OneDrive is called. Supported accounts: **any organizational directory and personal Microsoft
   accounts**. No redirect address.
2. **Authentication → Advanced settings → Allow public client flows: Yes.** Without it the code on the till does not work.
3. **API permissions → Add → Microsoft Graph → Delegated:** `Files.ReadWrite.AppFolder` and `offline_access`. Remove
   `User.Read`. Sale OS then sees its own folder and nothing else.
4. **Overview:** note the *Application (client) ID*. There is no secret.

## Into the build

In the repository's settings on GitHub (Secrets and variables → Actions):

| Name | Kind | From |
|---|---|---|
| `POS_GOOGLE_CLIENT_ID` | variable | Google, step 6 |
| `POS_GOOGLE_CLIENT_SECRET` | secret | Google, step 6 |
| `POS_ONEDRIVE_CLIENT_ID` | variable | Microsoft, step 4 |

The next packages (`release.yml`) show the buttons. While working on Sale OS, the same names in the environment do it.

**Then try one backup to each** on a till that only practises: sign in, look into the drive for the folder `Sale OS`
(Microsoft: `Apps/Sale OS`), and bring the till back on another device. The tests follow the companies' published
rules, but only the real ones can show that the registration is right.

## Looking at it without being registered

```sh
cargo run -p drive-stand-in            # prints what to set, and says yes to every code after some seconds
```

Its lines set, `cargo run -p pos-app` signs in to a drive that is only on this computer. A package that people install
does not listen to these addresses.
