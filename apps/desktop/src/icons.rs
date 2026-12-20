//! The app's icons: GPUI Kit's default set plus the few others the app draws. An icon that isn't
//! bundled draws as nothing, without an error, so every extra one must be listed here.

use std::borrow::Cow;

use gpui_kit::{
    AssetSource, Result, SharedString,
    assets::{Assets, icon_assets},
};

icon_assets!(ExtraIcons, [ImageOff, LayoutGrid, Rows3, Star, StarFill]);

pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match ExtraIcons.load(path) {
            Ok(Some(icon)) => Ok(Some(icon)),
            _ => Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut found = ExtraIcons.list(path)?;
        found.extend(Assets.list(path)?);
        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    use super::AppAssets;
    use gpui_kit::{AssetSource, assets::IconName};

    #[test]
    fn every_icon_the_app_draws_is_bundled() {
        for icon in [
            IconName::ImageOff,
            IconName::LayoutGrid,
            IconName::Rows3,
            IconName::ArrowUp,
            IconName::ArrowDown,
            IconName::Star,
            IconName::StarFill,
        ] {
            let path = icon.path();
            let svg = AppAssets.load(&path).ok().flatten();
            assert!(svg.is_some(), "{path} isn't bundled");
        }
    }
}
