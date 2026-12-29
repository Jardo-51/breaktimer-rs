use image::RgbaImage;
use image::imageops::{self, FilterType};

const ICON: &[u8] = include_bytes!("../../../assets/icon.png");

/// Returns the app icon scaled to a square of the given size.
pub fn load(size: u32) -> RgbaImage {
    let icon = image::load_from_memory(ICON).expect("the embedded icon is valid");
    imageops::resize(&icon.into_rgba8(), size, size, FilterType::Triangle)
}
