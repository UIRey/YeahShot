pub mod tack;
#[cfg(windows)]
pub(crate) mod paper;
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
    pub corner_radius: u32,
    pub tack: Option<std::sync::Arc<tack::Tack>>,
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
    pub frost: Vec<u8>,
    pub corner_radius: u32,
    pub tack:Option<String>,pub quick_pin:bool,
    pub id: String,
    pub kind: PinKind,
    pub width: u32,
    pub height: u32,
    pub blocks: Vec<ParagraphBlock>,
    pub translations: HashMap<usize, String>,
    pub color_info: Option<ColorPinInfo>,
}

impl PinData {
    // A bounded, blurred colour field. Never retain another full-size frame
    // or capture desktop pixels from behind an already pinned window.
    pub fn frost(&self)->Vec<u8>{
        if self.tack.is_none() || self.width==0 || self.height==0 || self.rgba.is_empty(){return Vec::new()}
        let thumb=image::RgbaImage::from_fn(48,32,|x,y|{
            let mut rgb=[0u32;3];
            for j in 0..4 {for i in 0..4 {
                let px=((x*4+i)*self.width/192).min(self.width-1);
                let py=((y*4+j)*self.height/128).min(self.height-1);
                let index=(py as usize*self.width as usize+px as usize)*4;
                let a=self.rgba[index+3] as u32;
                for k in 0..3 {rgb[k]+=(self.rgba[index+k] as u32*a+128*(255-a))/255}
            }}
            image::Rgba([(rgb[0]/16)as u8,(rgb[1]/16)as u8,(rgb[2]/16)as u8,255])
        });
        image::imageops::blur(&thumb,1.7).into_raw()
    }
    pub fn to_dto(&self) -> PinMetaDto {
        PinMetaDto {
            frost:self.frost(),
            corner_radius:self.corner_radius,
            tack:self.tack.as_ref().map(|t|format!("#{:06x}",t.rgb)),quick_pin:self.tack.as_ref().is_some_and(|t|t.quick),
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
