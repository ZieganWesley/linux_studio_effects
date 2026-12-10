use iced::widget::{button, container, image, pick_list, slider};
use iced::{Border, Theme};

const LOGO_BYTES: &[u8] = include_bytes!("../../assets/logo.png");

/// Embedded 128x128 Studio Effects logo handle.
pub fn logo_handle() -> image::Handle {
    image::Handle::from_bytes(LOGO_BYTES)
}

/// Elevated surface card that adapts automatically to light/dark portal themes.
pub fn card_style(theme: &Theme) -> container::Style {
    let palette = theme.extended_palette();
    container::Style {
        background: Some(palette.background.weak.color.into()),
        border: Border {
            color: palette.background.strong.color,
            width: 1.0,
            radius: 8.0.into(),
        },
        ..Default::default()
    }
}

/// Recessed media/console surface for camera preview, waveform, and debug console.
pub fn media_surface_style(theme: &Theme) -> container::Style {
    let palette = theme.extended_palette();
    container::Style {
        background: Some(palette.background.strong.color.into()),
        border: Border {
            color: palette.background.strong.color,
            width: 1.0,
            radius: 8.0.into(),
        },
        ..Default::default()
    }
}

/// 1px hairline horizontal divider.
pub fn divider_style(theme: &Theme) -> container::Style {
    let palette = theme.extended_palette();
    container::Style {
        background: Some(palette.background.strong.color.into()),
        ..Default::default()
    }
}

/// Highlighted warning/suspension banner.
pub fn warning_banner_style(theme: &Theme) -> container::Style {
    let palette = theme.extended_palette();
    container::Style {
        background: Some(palette.danger.weak.color.into()),
        text_color: Some(palette.danger.weak.text),
        border: Border {
            color: palette.danger.base.color,
            width: 1.0,
            radius: 6.0.into(),
        },
        ..Default::default()
    }
}

/// Semantic status pill (Active / Idle / Suspended).
pub fn status_pill_style(active: bool, suspended: bool) -> impl Fn(&Theme) -> container::Style {
    move |theme: &Theme| {
        let palette = theme.extended_palette();
        let (bg, fg, border_col) = if suspended {
            (
                palette.danger.weak.color,
                palette.danger.weak.text,
                palette.danger.base.color,
            )
        } else if active {
            (
                palette.success.weak.color,
                palette.success.weak.text,
                palette.success.base.color,
            )
        } else {
            (
                palette.background.strong.color,
                palette.background.base.text,
                palette.background.strong.color,
            )
        };

        container::Style {
            background: Some(bg.into()),
            text_color: Some(fg),
            border: Border {
                color: border_col,
                width: 1.0,
                radius: 12.0.into(),
            },
            ..Default::default()
        }
    }
}

/// DE-cohesive primary button (6px rounded corners).
pub fn de_button_primary(theme: &Theme, status: button::Status) -> button::Style {
    let mut style = button::primary(theme, status);
    style.border.radius = 6.0.into();
    style
}

/// DE-cohesive secondary button (6px rounded corners + 1px hairline border).
pub fn de_button_secondary(theme: &Theme, status: button::Status) -> button::Style {
    let mut style = button::secondary(theme, status);
    style.border.radius = 6.0.into();
    style.border.width = 1.0;
    style.border.color = theme.extended_palette().background.strong.color;
    style
}

/// DE-cohesive dropdown (`pick_list`) with 6px rounded corners and subtle border.
pub fn de_pick_list(theme: &Theme, status: pick_list::Status) -> pick_list::Style {
    let mut style = pick_list::default(theme, status);
    style.border.radius = 6.0.into();
    style.border.width = 1.0;
    style.border.color = theme.extended_palette().background.strong.color;
    style
}

/// DE-cohesive slider with clean 4px track.
pub fn de_slider(theme: &Theme, status: slider::Status) -> slider::Style {
    let mut style = slider::default(theme, status);
    style.rail.width = 4.0;
    style
}

/// Semi-transparent centered overlay button for toggling live previews.
pub fn preview_overlay_button(theme: &Theme, status: button::Status) -> button::Style {
    let palette = theme.extended_palette();
    let alpha = match status {
        button::Status::Hovered | button::Status::Pressed => 0.90,
        _ => 0.72,
    };
    let mut bg = palette.background.base.color;
    bg.a = alpha;
    let mut border_col = palette.primary.base.color;
    border_col.a = 0.72;
    button::Style {
        background: Some(bg.into()),
        text_color: palette.background.base.text,
        border: Border {
            color: border_col,
            width: 1.0,
            radius: 20.0.into(),
        },
        ..Default::default()
    }
}
