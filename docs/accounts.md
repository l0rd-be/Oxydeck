# Accounts and sign-in

## Accounts and roles

| Role | See | Control | Instances, users, settings |
|---|---|---|---|
| Viewer | their instances | no | no |
| Instance admin | their instances | their instances | no |
| Global admin | all | all | yes |

**Control** covers pause, resume, limits, priority, adding by link or file, deleting, "Clear queue" and retrying a
failure.

- In "Users", "+" adds a local account. The "Actions" menu of an account changes its access or password, or deletes it
- A new account is a Viewer without instances, unless chosen otherwise. A global admin has every instance
- An instance not given to an account appears nowhere for it: menu, totals, history and direct addresses included
- An instance admin can change neither the address nor the password of an instance: pointing it at their own server would
  send them the saved password or API key
- A change of access applies from the next request
- There is always a local global admin left. The one from the environment (`OXYDECK_ADMIN_USER`) is one by definition

## OpenID Connect sign-in

Oxydeck works with any OpenID Connect provider, such as Keycloak. On the provider side:

1. A confidential client, with the Authorization Code flow and PKCE
2. The redirect URL `<OXYDECK_PUBLIC_URL>/auth/callback`
3. The account's groups in the ID token, in the `groups` claim by default
4. A group allowed to sign in, and if needed a group of global admins

The rest is set in Settings, or through environment variables. Settings saved in the page take precedence over the
environment; a button goes back to it. The section stays folded unless it has just been saved or has an error.

- On first sign-in, an account is a Viewer without instances: give it access in "Users"
- Members of the global admin group are global admins with nothing more to set. That group does not replace the allowed
  group
- Local accounts keep working if the provider is down

Under "Advanced options":

- **Requested scopes** is typed, separated by spaces; empty means `openid profile groups`. `openid` is added first if
  left out, as OpenID Connect requires it. "Test" warns, without failing, of a scope the provider's discovery document
  does not list in `scopes_supported`: often a typo, though some providers accept scopes they don't publish
- **Claim that holds the groups** becomes a list once the issuer is typed, read from `claims_supported` on the server,
  within 4 seconds. A saved value stays offered, and "Other…" allows free text. Without a list, or if the provider does
  not answer, the field stays free text. Keycloak does not publish its `groups` claim: it stays chosen if it was
