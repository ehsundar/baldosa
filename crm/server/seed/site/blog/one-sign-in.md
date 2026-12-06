+++
kind = "post"
title = "One sign-in, more access"
summary = "Admins sign in like everyone else; what they may do is a role on the same account."
+++
There is no separate admin login. The identity service that signs everybody in also keeps **roles**: `admin` for everything, or one app's role such as `crm.editor`.

The gateway passes them to every app with the user's identity, and each app decides what a role allows. Editing these pages needs `crm.editor`; moderating tiles needs `baldosa.admin`.

```
identity grant someone@example.com crm.editor
```

Admin screens are BUI too, built and tested exactly like the screens members use.
