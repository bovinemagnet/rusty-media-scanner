-- Rust schema version 1: the logical tables of MyMediaScanner schema 27, unchanged, so a
-- Flutter snapshot imports column for column. Copied from tests/fixtures/flutter-schema-27/schema.sql
-- (Drift onCreate at MyMediaScanner 456c25d). Later Rust migrations evolve it on their own ledger.
CREATE TABLE "media_items" ("id" TEXT NOT NULL, "barcode" TEXT NOT NULL, "barcode_type" TEXT NOT NULL, "media_type" TEXT NOT NULL, "title" TEXT NOT NULL, "subtitle" TEXT NULL, "description" TEXT NULL, "cover_url" TEXT NULL, "year" INTEGER NULL, "publisher" TEXT NULL, "format" TEXT NULL, "genres" TEXT NOT NULL DEFAULT '[]', "extra_metadata" TEXT NOT NULL DEFAULT '{}', "source_apis" TEXT NOT NULL DEFAULT '[]', "user_rating" REAL NULL, "user_review" TEXT NULL, "critic_score" REAL NULL, "critic_source" TEXT NULL, "date_added" INTEGER NOT NULL, "date_scanned" INTEGER NOT NULL, "updated_at" INTEGER NOT NULL, "synced_at" INTEGER NULL, "deleted" INTEGER NOT NULL DEFAULT 0, "ownership_status" TEXT NOT NULL DEFAULT 'owned', "condition" TEXT NULL, "price_paid" REAL NULL, "acquired_at" INTEGER NULL, "retailer" TEXT NULL, "current_value" REAL NULL, "current_value_as_of" INTEGER NULL, "location_id" TEXT NULL, "series_id" TEXT NULL, "series_position" INTEGER NULL, "progress_current" INTEGER NULL, "progress_total" INTEGER NULL, "progress_unit" TEXT NULL, "started_at" INTEGER NULL, "completed_at" INTEGER NULL, "consumed" INTEGER NOT NULL DEFAULT 0, PRIMARY KEY ("id"));
CREATE TABLE "tags" ("id" TEXT NOT NULL, "name" TEXT NOT NULL UNIQUE, "colour" TEXT NULL, "updated_at" INTEGER NOT NULL, "deleted" INTEGER NOT NULL DEFAULT 0, PRIMARY KEY ("id"));
CREATE TABLE "media_item_tags" ("media_item_id" TEXT NOT NULL REFERENCES media_items (id), "tag_id" TEXT NOT NULL REFERENCES tags (id), "updated_at" INTEGER NOT NULL DEFAULT 0, "deleted" INTEGER NOT NULL DEFAULT 0, PRIMARY KEY ("media_item_id", "tag_id"));
CREATE TABLE "shelves" ("id" TEXT NOT NULL, "name" TEXT NOT NULL, "description" TEXT NULL, "sort_order" INTEGER NOT NULL DEFAULT 0, "updated_at" INTEGER NOT NULL, "deleted" INTEGER NOT NULL DEFAULT 0, PRIMARY KEY ("id"));
CREATE TABLE "shelf_items" ("shelf_id" TEXT NOT NULL REFERENCES shelves (id), "media_item_id" TEXT NOT NULL REFERENCES media_items (id), "position" INTEGER NOT NULL DEFAULT 0, "updated_at" INTEGER NOT NULL DEFAULT 0, "deleted" INTEGER NOT NULL DEFAULT 0, PRIMARY KEY ("shelf_id", "media_item_id"));
CREATE TABLE "barcode_cache" ("barcode" TEXT NOT NULL, "media_type_hint" TEXT NULL, "response_json" TEXT NOT NULL, "source_api" TEXT NOT NULL, "cached_at" INTEGER NOT NULL, PRIMARY KEY ("barcode"));
CREATE TABLE "sync_log" ("id" TEXT NOT NULL, "entity_type" TEXT NOT NULL, "entity_id" TEXT NOT NULL, "operation" TEXT NOT NULL, "payload_json" TEXT NOT NULL, "created_at" INTEGER NOT NULL, "attempted_at" INTEGER NULL, "synced" INTEGER NOT NULL DEFAULT 0, "error_message" TEXT NULL, "duration_ms" INTEGER NULL, "direction" TEXT NULL, "resolved_by" TEXT NULL, PRIMARY KEY ("id"));
CREATE TABLE "borrowers" ("id" TEXT NOT NULL, "name" TEXT NOT NULL, "email" TEXT NULL, "phone" TEXT NULL, "notes" TEXT NULL, "updated_at" INTEGER NOT NULL, "deleted" INTEGER NOT NULL DEFAULT 0, PRIMARY KEY ("id"));
CREATE TABLE "loans" ("id" TEXT NOT NULL, "media_item_id" TEXT NOT NULL REFERENCES media_items (id), "borrower_id" TEXT NOT NULL REFERENCES borrowers (id), "lent_at" INTEGER NOT NULL, "returned_at" INTEGER NULL, "due_at" INTEGER NULL, "notes" TEXT NULL, "updated_at" INTEGER NOT NULL, "deleted" INTEGER NOT NULL DEFAULT 0, PRIMARY KEY ("id"));
CREATE TABLE "rip_albums" ("id" TEXT NOT NULL, "library_path" TEXT NOT NULL, "artist" TEXT NULL, "album_title" TEXT NULL, "barcode" TEXT NULL, "track_count" INTEGER NOT NULL, "disc_count" INTEGER NOT NULL DEFAULT 1, "total_size_bytes" INTEGER NOT NULL, "media_item_id" TEXT NULL REFERENCES media_items (id), "last_scanned_at" INTEGER NOT NULL, "updated_at" INTEGER NOT NULL, "cue_file_path" TEXT NULL, "gnudb_disc_id" TEXT NULL, "cover_path" TEXT NULL, "deleted" INTEGER NOT NULL DEFAULT 0, PRIMARY KEY ("id"));
CREATE TABLE "rip_tracks" ("id" TEXT NOT NULL, "rip_album_id" TEXT NOT NULL REFERENCES rip_albums (id), "disc_number" INTEGER NOT NULL DEFAULT 1, "track_number" INTEGER NOT NULL, "title" TEXT NULL, "file_path" TEXT NOT NULL, "duration_ms" INTEGER NULL, "file_size_bytes" INTEGER NOT NULL, "updated_at" INTEGER NOT NULL, "start_ms" INTEGER NULL, "end_ms" INTEGER NULL, "accuraterip_status" TEXT NULL, "accuraterip_confidence" INTEGER NULL, "accuraterip_crc_v1" TEXT NULL, "accuraterip_crc_v2" TEXT NULL, "peak_level" REAL NULL, "track_quality" REAL NULL, "copy_crc" TEXT NULL, "click_count" INTEGER NULL, "pop_count" INTEGER NULL, "clipping_count" INTEGER NULL, "dropout_count" INTEGER NULL, "defect_confidence" REAL NULL, "rip_log_source" TEXT NULL, "quality_checked_at" INTEGER NULL, PRIMARY KEY ("id"));
CREATE TABLE "batch_sessions" ("id" TEXT NOT NULL, "created_at" INTEGER NOT NULL, "completed_at" INTEGER NULL, "status" TEXT NOT NULL DEFAULT 'active', "item_count" INTEGER NOT NULL DEFAULT 0, PRIMARY KEY ("id"));
CREATE TABLE "batch_queue_items" ("id" TEXT NOT NULL, "session_id" TEXT NOT NULL, "barcode" TEXT NOT NULL, "barcode_type" TEXT NOT NULL, "status" TEXT NOT NULL, "scanned_at" INTEGER NOT NULL, "metadata_json" TEXT NULL, "scan_result_json" TEXT NULL, "sort_order" INTEGER NOT NULL DEFAULT 0, PRIMARY KEY ("id"));
CREATE TABLE "playlists" ("id" TEXT NOT NULL, "name" TEXT NOT NULL, "description" TEXT NULL, "cover_album_id" TEXT NULL, "created_at" INTEGER NOT NULL, "updated_at" INTEGER NOT NULL, "deleted" INTEGER NOT NULL DEFAULT 0, PRIMARY KEY ("id"));
CREATE TABLE "playlist_tracks" ("id" TEXT NOT NULL, "playlist_id" TEXT NOT NULL REFERENCES playlists (id) ON DELETE CASCADE, "rip_track_id" TEXT NOT NULL REFERENCES rip_tracks (id) ON DELETE CASCADE, "sort_order" INTEGER NOT NULL, "added_at" INTEGER NOT NULL, PRIMARY KEY ("id"));
CREATE TABLE "locations" ("id" TEXT NOT NULL, "parent_id" TEXT NULL, "name" TEXT NOT NULL, "sort_order" INTEGER NOT NULL DEFAULT 0, "updated_at" INTEGER NOT NULL, "deleted" INTEGER NOT NULL DEFAULT 0, PRIMARY KEY ("id"));
CREATE TABLE "series" ("id" TEXT NOT NULL, "external_id" TEXT NOT NULL, "name" TEXT NOT NULL, "media_type" TEXT NOT NULL, "source" TEXT NOT NULL, "total_count" INTEGER NULL, "updated_at" INTEGER NOT NULL, "deleted" INTEGER NOT NULL DEFAULT 0, PRIMARY KEY ("id"), UNIQUE ("external_id"));
CREATE TABLE "tmdb_account_sync_items" ("id" TEXT NOT NULL, "media_item_id" TEXT NULL, "tmdb_id" INTEGER NOT NULL, "tmdb_media_type" TEXT NOT NULL, "barcode" TEXT NULL, "title_snapshot" TEXT NULL, "poster_path_snapshot" TEXT NULL, "tmdb_rating" REAL NULL, "local_rating_snapshot" REAL NULL, "watchlist" INTEGER NOT NULL DEFAULT 0 CHECK ("watchlist" IN (0, 1)), "favorite" INTEGER NOT NULL DEFAULT 0 CHECK ("favorite" IN (0, 1)), "list_ids_json" TEXT NOT NULL DEFAULT '[]', "account_state_json" TEXT NOT NULL DEFAULT '{}', "local_dirty" INTEGER NOT NULL DEFAULT 0 CHECK ("local_dirty" IN (0, 1)), "remote_dirty" INTEGER NOT NULL DEFAULT 0 CHECK ("remote_dirty" IN (0, 1)), "last_pulled_at" INTEGER NULL, "last_pushed_at" INTEGER NULL, "last_error" TEXT NULL, "created_at" INTEGER NOT NULL, "updated_at" INTEGER NOT NULL, PRIMARY KEY ("id"), UNIQUE ("tmdb_id", "tmdb_media_type"));
CREATE TABLE "sync_conflicts" ("entity_type" TEXT NOT NULL, "entity_id" TEXT NOT NULL, "field_name" TEXT NOT NULL, "local_value_json" TEXT NOT NULL, "remote_value_json" TEXT NOT NULL, "local_updated_at" INTEGER NOT NULL, "remote_updated_at" INTEGER NOT NULL, "detected_at" INTEGER NOT NULL, PRIMARY KEY ("entity_type", "entity_id", "field_name"));
CREATE VIRTUAL TABLE media_items_fts USING fts5(
        title,
        subtitle,
        description,
        publisher,
        genres,
        content='media_items',
        content_rowid='rowid'
      );
CREATE TRIGGER media_items_fts_insert
      AFTER INSERT ON media_items WHEN new.deleted = 0 BEGIN
        INSERT INTO media_items_fts(rowid, title, subtitle, description, publisher, genres)
        VALUES (new.rowid, new.title, new.subtitle, new.description, new.publisher, new.genres);
      END;
CREATE TRIGGER media_items_fts_update
      AFTER UPDATE ON media_items WHEN old.deleted = 0 BEGIN
        INSERT INTO media_items_fts(media_items_fts, rowid, title, subtitle, description, publisher, genres)
        VALUES ('delete', old.rowid, old.title, old.subtitle, old.description, old.publisher, old.genres);
      END;
CREATE TRIGGER media_items_fts_update_insert
      AFTER UPDATE ON media_items WHEN new.deleted = 0 BEGIN
        INSERT INTO media_items_fts(rowid, title, subtitle, description, publisher, genres)
        VALUES (new.rowid, new.title, new.subtitle, new.description, new.publisher, new.genres);
      END;
CREATE TRIGGER media_items_fts_delete
      AFTER DELETE ON media_items WHEN old.deleted = 0 BEGIN
        INSERT INTO media_items_fts(media_items_fts, rowid, title, subtitle, description, publisher, genres)
        VALUES ('delete', old.rowid, old.title, old.subtitle, old.description, old.publisher, old.genres);
      END;
CREATE INDEX idx_media_items_deleted ON media_items (deleted);
CREATE INDEX idx_media_items_type_date ON media_items (media_type, date_added);
CREATE INDEX idx_media_items_updated ON media_items (updated_at);
CREATE INDEX idx_media_items_barcode ON media_items (barcode);
CREATE INDEX idx_sync_log_synced ON sync_log (synced);
CREATE INDEX idx_loans_borrower ON loans (borrower_id);
CREATE INDEX idx_loans_active ON loans (returned_at);
CREATE INDEX idx_tmdb_bridge_media_item_id ON tmdb_account_sync_items(media_item_id);
CREATE INDEX idx_tmdb_bridge_barcode ON tmdb_account_sync_items(barcode);
CREATE INDEX idx_tmdb_bridge_dirty ON tmdb_account_sync_items(local_dirty, remote_dirty);
CREATE INDEX idx_media_items_status ON media_items (ownership_status, deleted, date_added);
CREATE INDEX idx_rip_albums_media_item ON rip_albums (media_item_id);
CREATE INDEX idx_rip_tracks_album ON rip_tracks (rip_album_id, disc_number, track_number);
