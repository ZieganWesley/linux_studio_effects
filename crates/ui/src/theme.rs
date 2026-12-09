use iced::futures::{SinkExt, Stream, StreamExt};
use iced::{stream, Color, Subscription, Theme};

use crate::state::Message;

/// Native desktop appearance & scaling read from `org.freedesktop.portal.Settings`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NativeThemeTokens {
    pub is_dark: bool,
    pub accent: Color,
    /// Additional DE text/UI scaling multiplier (on top of Wayland compositor DPI scaling).
    pub text_scale: f32,
}

impl Default for NativeThemeTokens {
    fn default() -> Self {
        Self {
            is_dark: true,
            accent: Color::from_rgb8(0x35, 0x84, 0xE4),
            text_scale: 1.0,
        }
    }
}

impl NativeThemeTokens {
    pub fn to_iced_theme(self) -> Theme {
        let palette = if self.is_dark {
            iced::theme::Palette {
                background: Color::from_rgb8(0x1E, 0x1E, 0x22),
                text: Color::from_rgb8(0xEE, 0xEE, 0xF2),
                primary: self.accent,
                success: Color::from_rgb8(0x33, 0xD1, 0x7A),
                warning: Color::from_rgb8(0xF6, 0xD3, 0x2D),
                danger: Color::from_rgb8(0xE0, 0x1B, 0x24),
            }
        } else {
            iced::theme::Palette {
                background: Color::from_rgb8(0xF6, 0xF6, 0xF8),
                text: Color::from_rgb8(0x1E, 0x1E, 0x22),
                primary: self.accent,
                success: Color::from_rgb8(0x26, 0xA2, 0x69),
                warning: Color::from_rgb8(0xE5, 0xA5, 0x0A),
                danger: Color::from_rgb8(0xC0, 0x1C, 0x28),
            }
        };

        Theme::custom("NativeWayland".to_string(), palette)
    }
}

/// Queries `org.freedesktop.portal.Settings` for `color-scheme`, `accent-color`,
/// and `text-scaling-factor` without linking GTK or Qt at runtime.
pub async fn read_portal_theme() -> NativeThemeTokens {
    let mut tokens = NativeThemeTokens::default();
    let Ok(conn) = zbus::Connection::session().await else {
        return tokens;
    };

    let Ok(proxy) = zbus::Proxy::new(
        &conn,
        "org.freedesktop.portal.Desktop",
        "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.Settings",
    )
    .await
    else {
        return tokens;
    };

    if let Ok(val) = proxy
        .call::<_, _, zbus::zvariant::OwnedValue>(
            "ReadOne",
            &("org.freedesktop.appearance", "color-scheme"),
        )
        .await
    {
        if let Ok(scheme) = u32::try_from(val) {
            tokens.is_dark = scheme != 2;
        }
    }

    if let Ok(val) = proxy
        .call::<_, _, zbus::zvariant::OwnedValue>(
            "ReadOne",
            &("org.freedesktop.appearance", "accent-color"),
        )
        .await
    {
        if let Ok((r, g, b)) = <(f64, f64, f64)>::try_from(val) {
            if (0.0..=1.0).contains(&r) && (0.0..=1.0).contains(&g) && (0.0..=1.0).contains(&b) {
                tokens.accent = Color::from_rgb(r as f32, g as f32, b as f32);
            }
        }
    }

    if let Ok(val) = proxy
        .call::<_, _, zbus::zvariant::OwnedValue>(
            "ReadOne",
            &("org.gnome.desktop.interface", "text-scaling-factor"),
        )
        .await
    {
        if let Ok(scale) = f64::try_from(val) {
            if (0.5..=3.0).contains(&scale) {
                tokens.text_scale = scale as f32;
            }
        }
    }

    tokens
}

fn portal_theme_stream() -> impl Stream<Item = Message> {
    stream::channel(8, |mut output: iced::futures::channel::mpsc::Sender<Message>| async move {
        let Ok(conn) = zbus::Connection::session().await else {
            std::future::pending::<()>().await;
            return;
        };
        let Ok(proxy) = zbus::Proxy::new(
            &conn,
            "org.freedesktop.portal.Desktop",
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.Settings",
        )
        .await
        else {
            std::future::pending::<()>().await;
            return;
        };

        let Ok(mut signals) = proxy.receive_signal("SettingChanged").await else {
            std::future::pending::<()>().await;
            return;
        };

        while let Some(msg) = signals.next().await {
            if let Ok((ns, key, _val)) =
                msg.body()
                    .deserialize::<(String, String, zbus::zvariant::OwnedValue)>()
            {
                let theme_changed = ns == "org.freedesktop.appearance"
                    && (key == "color-scheme" || key == "accent-color");
                let scale_changed =
                    ns == "org.gnome.desktop.interface" && key == "text-scaling-factor";
                if theme_changed || scale_changed {
                    let tokens = read_portal_theme().await;
                    let _ = output.send(Message::ThemeLoaded(tokens)).await;
                }
            }
        }
    })
}

/// Live D-Bus subscription that reacts immediately when the desktop switches
/// between light/dark mode, accent color, or DE text scaling factor.
pub fn portal_theme_subscription() -> Subscription<Message> {
    Subscription::run(portal_theme_stream)
}
