-- How a page prints (cms/docs/shared-pages-and-print.md §2, ADR-0035): part of its content, so it is
-- drafted, published and restored with the blocks. {"print": "a4" | absent, "look": "screen" | "paper",
-- "file_name": text | absent}, checked by the server on every write.
ALTER TABLE pages
    ADD COLUMN layout jsonb NOT NULL DEFAULT '{}' CHECK (jsonb_typeof(layout) = 'object');
ALTER TABLE page_revisions
    ADD COLUMN layout jsonb NOT NULL DEFAULT '{}' CHECK (jsonb_typeof(layout) = 'object');
