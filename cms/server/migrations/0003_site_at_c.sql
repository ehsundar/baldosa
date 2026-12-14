-- The CMS's own pages and blog moved from /cms to /c (the gateway redirects the old path). Share links
-- are built from a space's base_path.
UPDATE spaces
   SET base_path = '/c',
       description = 'The CMS''s own pages and the blog, at /c/.'
 WHERE id = 'site' AND base_path = '/cms';
