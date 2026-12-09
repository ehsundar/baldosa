+++
kind = "post"
title = "One sign-in, more access"
summary = "Admins sign in like everyone else; what anyone may do is a set of permissions on the same account."
+++
There is no separate admin login. The identity service that signs everybody in also decides what each person may do.

- **Every action has a permission**, named after it: buying a tile needs `baldosa.rental.create`, publishing a page `cms.admin.page.publish`.
- **Roles are sets of permissions.** Everyone gets `member`, which holds the everyday actions of every app; `cms.editor` holds the content admin; `admin` holds everything.
- **People get roles.** Switching something off for one person means giving them a role without it; switching a new feature on for a few means a role with it.

The gateway sends each app only the permissions that concern it, and the app checks one before every action.

```
identity grant someone@example.com cms.editor
```

Admin screens are BUI too, built and tested exactly like the screens members use.
