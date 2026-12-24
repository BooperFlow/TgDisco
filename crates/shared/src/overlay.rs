use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Corner {
    pub const ALL: [Self; 4] = [Self::TopLeft, Self::TopRight, Self::BottomLeft, Self::BottomRight];

    pub fn label(self) -> &'static str {
        match self {
            Self::TopLeft => "Слева сверху",
            Self::TopRight => "Справа сверху",
            Self::BottomLeft => "Слева снизу",
            Self::BottomRight => "Справа снизу",
        }
    }

    /// Левый верхний угол окна `size` на экране `screen` с отступом `margin`.
    pub fn place(self, screen: (i32, i32), size: (i32, i32), margin: i32) -> (i32, i32) {
        let right = screen.0 - size.0 - margin;
        let bottom = screen.1 - size.1 - margin;
        match self {
            Self::TopLeft => (margin, margin),
            Self::TopRight => (right, margin),
            Self::BottomLeft => (margin, bottom),
            Self::BottomRight => (right, bottom),
        }
    }
}

/// Окошко поверх игр: кто в канале и кто сейчас говорит.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OverlaySettings {
    pub enabled: bool,
    pub corner: Corner,
    /// 0.2..1.0
    pub opacity: f32,
    /// Показывать только говорящих.
    pub speaking_only: bool,
}

impl Default for OverlaySettings {
    fn default() -> Self {
        Self { enabled: false, corner: Corner::TopLeft, opacity: 0.85, speaking_only: false }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corners_keep_the_window_on_screen() {
        for corner in Corner::ALL {
            let (x, y) = corner.place((1920, 1080), (260, 400), 16);
            assert!(x >= 16 && y >= 16 && x + 260 <= 1904 && y + 400 <= 1064, "{corner:?}");
        }
    }
}
