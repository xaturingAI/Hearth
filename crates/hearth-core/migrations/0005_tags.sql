-- Store tags and Epic categories (phase-6-plan.md, 2026-12-12).

-- A tag the store gives an entry: 'unreal_engine' = Unreal Engine content
-- (plugins, Blueprints, sample projects, the engine): hidden in the library
-- unless [library] show_unreal_engine is on.
ALTER TABLE games ADD COLUMN tag TEXT;

-- Epic catalog categories (JSON list of paths) and the Unreal Engine flag.
ALTER TABLE epic_games ADD COLUMN categories TEXT;
ALTER TABLE epic_games ADD COLUMN unreal INTEGER NOT NULL DEFAULT 0;

-- Ask the catalog again so every cached item gets its categories.
UPDATE epic_games SET catalog_fetched_at = 0;
