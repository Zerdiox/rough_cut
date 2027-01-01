pub struct Bundle {
    pub manifest: &'static str,
    pub payload: &'static [u8],
}

pub const TOOLS: &str = include_str!(env!("ROUGHCUT_TOOLS_FETCHED"));
pub const NOTICES: &str = include_str!(env!("ROUGHCUT_NOTICES"));

#[cfg(feature = "bundled-tools")]
pub const BUNDLE: Option<Bundle> = Some(Bundle {
    manifest: include_str!(concat!(env!("ROUGHCUT_BUNDLE"), "/manifest.json")),
    payload: include_bytes!(concat!(env!("ROUGHCUT_BUNDLE"), "/tools.zst")),
});

#[cfg(not(feature = "bundled-tools"))]
pub const BUNDLE: Option<Bundle> = None;
