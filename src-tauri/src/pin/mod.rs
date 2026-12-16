#[cfg(windows)]
pub(crate) mod card;
#[cfg(windows)]
mod paint;
#[cfg(windows)]
pub(crate) mod picture;

use crate::layout::ParagraphBlock;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ColorPinInfo {
    pub hex: String,
    pub rgb: String,
    pub hsl: String,
    pub oklch: String,
    pub text_color: String,
    pub contrast_white: String,
    pub contrast_black: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PinKind {
    Image,
    Translate,
    Color,
}

#[derive(Debug, Clone)]
pub struct PinData {
    pub id: String,
    pub kind: PinKind,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub blocks: Vec<ParagraphBlock>,
    pub translations: HashMap<usize, String>,
    pub color_info: Option<ColorPinInfo>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PinMetaDto {
    pub id: String,
    pub kind: PinKind,
    pub width: u32,
    pub height: u32,
    pub blocks: Vec<ParagraphBlock>,
    pub translations: HashMap<usize, String>,
    pub color_info: Option<ColorPinInfo>,
}

impl PinData {
    pub fn to_dto(&self) -> PinMetaDto {
        PinMetaDto {
            id: self.id.clone(),
            kind: self.kind.clone(),
            width: self.width,
            height: self.height,
            blocks: self.blocks.clone(),
            translations: self.translations.clone(),
            color_info: self.color_info.clone(),
        }
    }
}
