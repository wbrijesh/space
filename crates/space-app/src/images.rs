//! Images attached to a message: normalized with macOS ImageIO (`space_media::images`, shared
//! with the server, which does the same for a phone's pictures), drawn here by GPUI.

pub use space_media::images::*;

/// GPUI's format for a prepared image.
pub trait GpuiFormat {
    fn gpui_format(&self) -> gpui::ImageFormat;
}

impl GpuiFormat for Prepared {
    fn gpui_format(&self) -> gpui::ImageFormat {
        if self.mime == "image/png" { gpui::ImageFormat::Png } else { gpui::ImageFormat::Jpeg }
    }
}
