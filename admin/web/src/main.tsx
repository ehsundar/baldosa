/**
 * The admin site (ADR-0024, admin/docs/admin.md): the shared admin shell from @ehsandar/bui. It lists the
 * apps the identity service has registered and shows each one's admin section; nothing here names an
 * app, so adding, stopping or removing an app needs no change in this package.
 */
import { createAdminApp } from '@ehsandar/bui';
import './main.css';

declare const __ADMIN_VERSION__: string;

createAdminApp({
  basePath: import.meta.env.BASE_URL,
  version: __ADMIN_VERSION__,
});
