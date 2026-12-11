# Microsoft sign-in setup

FluxWB signs players in with their Microsoft account so it can launch Minecraft: Java Edition. This needs a Microsoft Entra (Azure) app registration that Mojang has approved for the Minecraft API. You only do this once, as the person building or distributing FluxWB. Players never need it.

Checked against Microsoft's device code flow docs and the Minecraft Wiki's Microsoft authentication page in December 2026. Re-check both if something stops working.

## 1. Register the app

1. Open the [Microsoft Entra admin center](https://entra.microsoft.com/) → **App registrations** → **New registration**.
2. Name it (for example "FluxWB").
3. **Supported account types:** "Personal Microsoft accounts only". Minecraft sign-in must use the `consumers` tenant; other tenants are rejected.
4. Leave the redirect URI empty. FluxWB uses the device code flow, which doesn't redirect.
5. After creating it, open **Authentication** and set **Allow public client flows** to **Yes**. The device code flow needs it, and FluxWB is a public client, so there is no client secret.
6. Copy the **Application (client) ID**, a GUID like `00000000-0000-0000-0000-000000000000`. It identifies the app and isn't a secret.

No API permissions need adding: FluxWB asks for `XboxLive.signin offline_access` when the player signs in.

## 2. Ask Mojang for Minecraft API access

Apps registered after May 2023 must be reviewed before they can get a Minecraft access token. Submit the client ID through the form at <https://aka.ms/mce-reviewappid> and wait for approval. Until then, sign-in fails at the last step, and FluxWB says "Minecraft hasn't approved FluxWB's sign-in yet".

## 3. Give FluxWB the client ID

Set it once on the FluxWB website (the `FluxWB-Website` project, served at `fluxwb.webbeck.org`) as the Railway variable `MSA_CLIENT_ID`. The app reads it from `GET /config` the first time someone signs in, so players never enter it.

For local builds with no website, `FLUXWB_MSA_CLIENT_ID=<id> pnpm build` bakes in a fallback. `FLUXWB_API_URL` points the app at another website, for example `http://localhost:3000` while developing it.

## How sign-in works

1. FluxWB asks Microsoft for a device code (`/consumers/oauth2/v2.0/devicecode`) and shows the code. The player enters it on Microsoft's page in their browser, so FluxWB never sees their password.
2. FluxWB polls `/token` until the player finishes, which gives a Microsoft access token and refresh token.
3. Xbox Live (`user.auth.xboxlive.com`), then XSTS (`xsts.auth.xboxlive.com`, relying party `rp://api.minecraftservices.com/`), then Minecraft (`api.minecraftservices.com/authentication/login_with_xbox`).
4. Ownership check (`/entitlements/mcstore`: Minecraft or Game Pass), then the profile (`/minecraft/profile`).

## Where tokens live

- **Microsoft refresh token:** in the OS keychain (Windows Credential Manager, or Secret Service on Linux), split into parts because Windows caps the size of one entry. It's replaced on every refresh, as Microsoft asks.
- **Minecraft access token:** in memory only, refreshed silently five minutes before it expires.
- **Account list (name, UUID, skin link):** in FluxWB's database. There are no secrets in it.
- Logs record only the host, path and status of each request, never tokens.

If the refresh token stops working (expired, revoked, password changed), the account shows **Sign in again**.

## Errors players may see

| Message                                        | Cause                                                                    |
| ---------------------------------------------- | ------------------------------------------------------------------------ |
| No Xbox profile yet                            | The Microsoft account never created an Xbox profile (XSTS `2148916233`). |
| Child account                                  | Under 18 and not in a Microsoft family (`2148916238`).                   |
| Not available in this region                   | Xbox Live isn't available there (`2148916235`).                          |
| Adult verification needed                      | South Korean accounts (`2148916236`/`2148916237`).                       |
| Doesn't own Minecraft                          | The entitlements list is empty.                                          |
| No Minecraft profile yet                       | Game Pass players who never opened the official launcher to pick a name. |
| Minecraft hasn't approved FluxWB's sign-in yet | The client ID isn't approved by Mojang yet (step 2).                     |
