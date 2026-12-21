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

The rest is set in Settings, or through the [environment variables](configuration.md#environment-variables). Settings
saved in the page take precedence over the environment; a button goes back to it.

- On first sign-in, an account is a Viewer without instances: give it access in "Users"
- Members of the global admin group are global admins with nothing more to set. That group does not replace the allowed
  group
- Local accounts keep working if the provider is down

"Advanced options" holds the requested scopes and the claim that holds the groups; their defaults are those of the
environment variables. `openid` is always requested, as OpenID Connect requires it. "Test" warns, without failing, of a
scope the provider does not list: often a typo, though some providers accept scopes they don't publish.
