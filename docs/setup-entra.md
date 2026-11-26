# Registering the Entra application

Comms is a *public client*: no secret is ever stored. You (or your organisation) register an app once; its **client ID** goes into the config.

1. Open <https://entra.microsoft.com> → **Applications → App registrations → New registration**.
   (Any Microsoft work/school account can register an app in its own tenant; if your organisation restricts this, ask IT or use a free developer tenant.)
2. Name: `Comms`. **Supported account types:** *Accounts in any organizational directory (multitenant)* — this lets you sign in with your work or school account even when the app is registered in another tenant. A single-tenant registration works too if you set `tenant = "<tenant id>"`.
3. **Redirect URI:** platform *Mobile and desktop applications*, value `http://localhost`.
4. After creating: **Authentication → Advanced settings → Allow public client flows = Yes** (required for `login --device-code`).
5. **API permissions → Add → Microsoft Graph → Delegated**:

   | Permission | Needed for | Admin consent |
   |---|---|---|
   | `User.Read`, `offline_access` | sign-in, staying signed in | no |
   | `Chat.ReadBasic`, `Chat.Read` | list and read chats | no |
   | `ChatMessage.Send` | send chat messages | no |
   | `Team.ReadBasic.All`, `Channel.ReadBasic.All` | list teams and channels | no |
   | `ChannelMessage.Send` | post to channels | no |
   | `ChannelMessage.Read.All` | **read channel messages** | **yes** |

   You do not have to pre-add these: Comms requests them at sign-in. Registering them just makes the consent screen predictable.
6. Copy the **Application (client) ID** into `~/.config/comms/config.toml` (`comms paths` shows the location):

   ```toml
   client_id = "…"
   tenant = "organizations"   # or your tenant id / domain
   channels = "read"          # "basic" = list + post only, "off" = chats only
   ```

## If sign-in fails

| Message | Meaning |
|---|---|
| "requires administrator approval" (`AADSTS65001/90094`), or "Need admin approval" | The organisation does not let you approve this app yourself. See {ref}`admin-approval` below. |
| `AADSTS7000218` | Enable *Allow public client flows* (step 4). |
| `AADSTS50194` | Registration is single-tenant: set `tenant` to its tenant id. |
| `AADSTS53003` / Conditional Access | Policy blocked this flow; try the other of browser / `--device-code`. |
| "no secure credential store" | Install/unlock a Secret Service provider (GNOME Keyring, KeePassXC). Comms never falls back to plaintext. |

(admin-approval)=
## If your organisation requires administrator approval

Many organisations turn off user consent, so every app that is not Microsoft's own needs an administrator's approval first. The sign-in page then says *Need admin approval* (in your language), and asking for fewer permissions does not help.

1. Decide which permissions you want approved. Set `channels` in the config first, because the request lists exactly what that setting asks for. `channels = "read"` includes channel messages, so a single approval covers everything Comms does today.
2. Run:

   ```bash
   comms admin-consent
   ```

   It prints the client ID, each permission and what it is for, which ones always need an administrator, and an **admin-consent link**. An administrator opens that link, signs in and accepts, and that approves Comms for the whole organisation. It also names the two alternatives administrators often prefer: approving it for your account only, or registering Comms in their own tenant and giving you that client ID.
3. Send that output to your IT helpdesk and ask for **admin consent for a third-party Entra application** (that phrasing reaches the Microsoft 365 administrators). Nothing in it is secret: a public client has no secret, and the client ID only identifies the registration.
4. Once they confirm, run `comms login`.

If you add a permission later, for example by switching `channels` from `"off"` to `"read"`, your organisation has to approve it again.

## Privacy

Messages are cached unencrypted in `~/.local/share/comms/comms.db` (mode `0600`, directory `0700`), protected only by OS file permissions. `comms logout --wipe-cache` deletes the cache. Nothing is sent anywhere except Microsoft Graph; there is no telemetry. Logs (`comms.log`) never contain message text or tokens. Check your organisation's policy on storing Teams data locally.
