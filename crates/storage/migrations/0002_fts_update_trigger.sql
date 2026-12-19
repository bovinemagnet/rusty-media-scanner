-- MyMediaScanner's two AFTER UPDATE triggers fire newest first, so `media_items_fts_update_insert`
-- indexed the new text before `media_items_fts_update` removed the old. The removal then took the
-- words the two texts shared and the row's size, so an edited item dropped out of search and a
-- ranked search over it failed as "malformed". One trigger removes, then adds, in a fixed order.
DROP TRIGGER media_items_fts_update;
DROP TRIGGER media_items_fts_update_insert;
CREATE TRIGGER media_items_fts_update
      AFTER UPDATE ON media_items BEGIN
        INSERT INTO media_items_fts(media_items_fts, rowid, title, subtitle, description, publisher, genres)
        SELECT 'delete', old.rowid, old.title, old.subtitle, old.description, old.publisher, old.genres
        WHERE old.deleted = 0;
        INSERT INTO media_items_fts(rowid, title, subtitle, description, publisher, genres)
        SELECT new.rowid, new.title, new.subtitle, new.description, new.publisher, new.genres
        WHERE new.deleted = 0;
      END;
-- Refill from the live rows, repairing any damage from edits made under schema 1. Not `rebuild`,
-- which would index soft-deleted rows too.
INSERT INTO media_items_fts(media_items_fts) VALUES ('delete-all');
INSERT INTO media_items_fts(rowid, title, subtitle, description, publisher, genres)
  SELECT rowid, title, subtitle, description, publisher, genres FROM media_items WHERE deleted = 0;
