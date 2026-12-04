//! Assets: the kit's icons plus the official app's images under `bbl/<file>` (read
//! from the installed app), so GPUI `svg()` can draw official icons as tinted masks.
use gpui_kit::*;
use std::borrow::Cow;

pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some(rest) = path.strip_prefix("bbl/") {
            let p = super::res::images_dir().join(rest);
            return Ok(std::fs::read(p).ok().map(Cow::Owned));
        }
        gpui_kit::assets::Assets.load(path)
    }
    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        gpui_kit::assets::Assets.list(path)
    }
}
