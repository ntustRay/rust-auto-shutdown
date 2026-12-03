use serde::Deserialize;
use std::sync::LazyLock;

pub(crate) static TOKENS: LazyLock<Tokens> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../vendor/micro-cues/tokens.json"))
        .expect("bundled micro-cues design tokens must match the native theme")
});

#[derive(Deserialize)]
pub(crate) struct Tokens {
    pub control: Control,
    pub layout: Layout,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Control {
    pub radius_px: u8,
    pub min_height_px: f32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Layout {
    pub gap_px: f32,
    pub panel_padding_px: i8,
}
